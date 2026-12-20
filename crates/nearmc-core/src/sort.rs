//! Panel sort orders (FAR: Ctrl+F3…F7).

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::entry::Entry;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    #[default]
    Name,
    Extension,
    Modified,
    Size,
    /// Directory order as the file system returns it.
    Unsorted,
}

impl SortKey {
    /// Letter shown in the panel corner, as FAR does.
    #[must_use]
    pub const fn letter(self) -> char {
        match self {
            Self::Name => 'n',
            Self::Extension => 'x',
            Self::Modified => 'm',
            Self::Size => 's',
            Self::Unsorted => 'u',
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => crate::t!("Název", "Name"),
            Self::Extension => crate::t!("Přípona", "Extension"),
            Self::Modified => crate::t!("Čas změny", "Modification time"),
            Self::Size => crate::t!("Velikost", "Size"),
            Self::Unsorted => crate::t!("Neřazeno", "Unsorted"),
        }
    }

    pub const ALL: [Self; 5] = [Self::Name, Self::Extension, Self::Modified, Self::Size, Self::Unsorted];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortMode {
    pub key: SortKey,
    pub reverse: bool,
}

/// Sorts a listing: `..` first, then directories, then everything else;
/// within each group by `mode` (ties broken by name). Reversing flips the
/// order inside the groups but keeps directories on top, like FAR.
pub fn sort_entries(entries: &mut [Entry], mode: SortMode) {
    if mode.key == SortKey::Unsorted {
        // Stable: keeps the file system order inside each group.
        entries.sort_by_key(group);
        if mode.reverse {
            reverse_groups(entries);
        }
        return;
    }
    if mode.key == SortKey::Extension {
        // Extensions are computed once per entry, not per comparison: by
        // name first, then a stable sort by extension keeps names in order.
        sort_entries(entries, SortMode { key: SortKey::Name, reverse: mode.reverse });
        if mode.reverse {
            entries.sort_by_cached_key(|e| (group(e), std::cmp::Reverse(e.extension())));
        } else {
            entries.sort_by_cached_key(|e| (group(e), e.extension()));
        }
        return;
    }
    entries.sort_by(|a, b| {
        group(a).cmp(&group(b)).then_with(|| {
            let ord = compare(a, b, mode.key);
            if mode.reverse { ord.reverse() } else { ord }
        })
    });
}

fn group(entry: &Entry) -> u8 {
    if entry.is_parent() {
        0
    } else if entry.is_dir_like() {
        1
    } else {
        2
    }
}

fn reverse_groups(entries: &mut [Entry]) {
    let mut start = 0;
    while start < entries.len() {
        let g = group(&entries[start]);
        let end = entries[start..].iter().position(|e| group(e) != g).map_or(entries.len(), |p| start + p);
        entries[start..end].reverse();
        start = end;
    }
}

fn compare(a: &Entry, b: &Entry, key: SortKey) -> Ordering {
    let by_name = || natural_cmp(&a.display, &b.display);
    match key {
        SortKey::Name | SortKey::Unsorted | SortKey::Extension => by_name(),
        // Newest first, like FAR's default for modification time.
        SortKey::Modified => b.modified.cmp(&a.modified).then_with(by_name),
        // Largest first.
        SortKey::Size => b.size.cmp(&a.size).then_with(by_name),
    }
}

/// Case-insensitive natural order: digit runs compare by value, so
/// `file2` sorts before `file10`.
///
/// Runs on every comparison of every sort, so it works on bytes and does
/// not allocate; non-ASCII characters are decoded only where they occur.
#[must_use]
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    // Byte positions, always at character boundaries.
    let (mut ia, mut ib) = (0, 0);
    loop {
        let (Some(&ca), Some(&cb)) = (ab.get(ia), bb.get(ib)) else {
            return match (ia < ab.len(), ib < bb.len()) {
                (false, false) => a.cmp(b),
                (false, true) => Ordering::Less,
                _ => Ordering::Greater,
            };
        };
        let ord = if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let na = digits(&ab[ia..]);
            let nb = digits(&bb[ib..]);
            ia += na.len();
            ib += nb.len();
            let (ta, tb) = (trim_zeros(na), trim_zeros(nb));
            ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)).then_with(|| na.len().cmp(&nb.len()))
        } else if ca.is_ascii() && cb.is_ascii() {
            ia += 1;
            ib += 1;
            ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase())
        } else {
            let cx = a[ia..].chars().next().unwrap_or('\0');
            let cy = b[ib..].chars().next().unwrap_or('\0');
            ia += cx.len_utf8();
            ib += cy.len_utf8();
            fold(cx).cmp(&fold(cy))
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
}

/// The run of ASCII digits at the start of `bytes`.
fn digits(bytes: &[u8]) -> &[u8] {
    let len = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    &bytes[..len]
}

fn trim_zeros(digits: &[u8]) -> &[u8] {
    let zeros = digits.iter().take_while(|&&b| b == b'0').count();
    &digits[zeros..]
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::EntryKind;

    #[test]
    fn natural_order() {
        let mut names = vec!["file10", "File2", "file1", "a", "B"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["a", "B", "file1", "File2", "file10"]);
        assert_eq!(natural_cmp("x01", "x1"), Ordering::Greater);
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.display.as_str()).collect()
    }

    #[test]
    fn directories_stay_on_top() {
        let mut entries = vec![
            Entry::new("b.txt", EntryKind::File),
            Entry::new("zdir", EntryKind::Dir),
            Entry::parent(),
            Entry::new("a.rs", EntryKind::File),
            Entry::new("adir", EntryKind::Dir),
        ];
        sort_entries(&mut entries, SortMode::default());
        assert_eq!(names(&entries), ["..", "adir", "zdir", "a.rs", "b.txt"]);
        sort_entries(&mut entries, SortMode { key: SortKey::Name, reverse: true });
        assert_eq!(names(&entries), ["..", "zdir", "adir", "b.txt", "a.rs"]);
        sort_entries(&mut entries, SortMode { key: SortKey::Extension, reverse: false });
        assert_eq!(names(&entries), ["..", "adir", "zdir", "a.rs", "b.txt"]);
        entries.push(Entry::new("c.rs", EntryKind::File));
        entries.push(Entry::new("Makefile", EntryKind::File));
        sort_entries(&mut entries, SortMode { key: SortKey::Extension, reverse: false });
        assert_eq!(names(&entries), ["..", "adir", "zdir", "Makefile", "a.rs", "c.rs", "b.txt"]);
        sort_entries(&mut entries, SortMode { key: SortKey::Extension, reverse: true });
        assert_eq!(names(&entries), ["..", "zdir", "adir", "b.txt", "c.rs", "a.rs", "Makefile"]);
    }

    #[test]
    fn size_sorts_largest_first() {
        let mut small = Entry::new("small", EntryKind::File);
        small.size = 1;
        let mut big = Entry::new("big", EntryKind::File);
        big.size = 100;
        let mut entries = vec![small, big];
        sort_entries(&mut entries, SortMode { key: SortKey::Size, reverse: false });
        assert_eq!(names(&entries), ["big", "small"]);
    }
}
