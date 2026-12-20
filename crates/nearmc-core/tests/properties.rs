//! Property tests: sorting, masks, quick search and selection hold their
//! rules for any names, not only the examples in the unit tests.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use nearmc_core::glob::{mask_match, prefix_match, wildcard_match};
use nearmc_core::sort::{natural_cmp, sort_entries};
use nearmc_core::{Entry, EntryKind, MaskSet, Panel, SortKey, SortMode};
use proptest::prelude::*;

/// Names from a small alphabet, so that equal prefixes, digit runs, case
/// differences and punctuation meet often.
fn name() -> impl Strategy<Value = String> {
    "[aAbB0-9._ -]{0,8}"
}

/// A name that a directory can hold (not empty, not `..`).
fn file_name() -> impl Strategy<Value = String> {
    "[aAbBcž0-9._-]{1,8}".prop_filter("not . or ..", |n| n != "." && n != "..")
}

fn entry() -> impl Strategy<Value = Entry> {
    (file_name(), 0u8..3, 0u64..5, proptest::option::of(0u64..5)).prop_map(|(name, kind, size, time)| {
        let kind = match kind {
            0 => EntryKind::Dir,
            1 => EntryKind::File,
            _ => EntryKind::Symlink { to_dir: false, broken: false },
        };
        let mut entry = Entry::new(name, kind);
        entry.size = size;
        entry.modified = time.map(|t| SystemTime::UNIX_EPOCH + Duration::from_secs(t));
        entry
    })
}

/// Entries with distinct names, as a directory has them.
fn listing() -> impl Strategy<Value = Vec<Entry>> {
    proptest::collection::vec(entry(), 0..24).prop_map(|entries| {
        let mut seen = HashSet::new();
        entries.into_iter().filter(|e| seen.insert(e.name.clone())).collect()
    })
}

fn mode() -> impl Strategy<Value = SortMode> {
    (0..SortKey::ALL.len(), any::<bool>()).prop_map(|(key, reverse)| SortMode { key: SortKey::ALL[key], reverse })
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

/// A slow but obviously right wildcard matcher to compare with.
fn reference_match(pattern: &[char], text: &[char]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => (0..=text.len()).any(|i| reference_match(rest, &text[i..])),
        Some(('?', rest)) => !text.is_empty() && reference_match(rest, &text[1..]),
        Some((c, rest)) => text.first() == Some(c) && reference_match(rest, &text[1..]),
    }
}

/// The first, simple version of `natural_cmp` (on chars, allocating),
/// which the fast one must agree with.
fn reference_natural_cmp(a: &str, b: &str) -> Ordering {
    fn digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
        let mut digits = String::new();
        while let Some(c) = chars.next_if(char::is_ascii_digit) {
            digits.push(c);
        }
        digits
    }
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (na, nb) = (digits(&mut ai), digits(&mut bi));
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)).then_with(|| na.len().cmp(&nb.len()));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = fold(x).cmp(&fold(y));
                if ord != Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

fn lower(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn panel_with(entries: Vec<Entry>) -> Panel {
    let mut panel = Panel::new(PathBuf::from("/p"));
    panel.set_listing(PathBuf::from("/p"), entries, None);
    panel
}

fn selected(panel: &Panel) -> HashSet<String> {
    panel.entries().iter().filter(|e| panel.is_selected(e)).map(|e| e.display.clone()).collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn natural_order_is_a_total_order(a in name(), b in name(), c in name()) {
        prop_assert_eq!(natural_cmp(&a, &b), natural_cmp(&b, &a).reverse());
        prop_assert_eq!(natural_cmp(&a, &b) == Ordering::Equal, a == b);
        if natural_cmp(&a, &b) != Ordering::Greater && natural_cmp(&b, &c) != Ordering::Greater {
            prop_assert_ne!(natural_cmp(&a, &c), Ordering::Greater, "{:?} <= {:?} <= {:?}", a, b, c);
        }
    }

    #[test]
    fn natural_order_agrees_with_the_reference(a in "[aAžŽ0-9_ÉéİßΣ€]{0,8}", b in "[aAžŽ0-9_ÉéİßΣ€]{0,8}") {
        prop_assert_eq!(natural_cmp(&a, &b), reference_natural_cmp(&a, &b), "{:?} vs {:?}", a, b);
        let shared = format!("{a}{b}");
        prop_assert_eq!(natural_cmp(&shared, &a), reference_natural_cmp(&shared, &a));
    }

    #[test]
    fn numbers_sort_by_value(prefix in "[a-z]{0,3}", x in 0u32..100_000, y in 0u32..100_000) {
        prop_assert_eq!(natural_cmp(&format!("{prefix}{x}"), &format!("{prefix}{y}")), x.cmp(&y));
    }

    #[test]
    fn sorting_keeps_the_entries_and_the_groups(mut entries in listing(), mode in mode(), parent in any::<bool>()) {
        if parent {
            entries.push(Entry::parent());
        }
        let before: HashSet<_> = entries.iter().map(|e| e.name.clone()).collect();
        sort_entries(&mut entries, mode);
        let after: HashSet<_> = entries.iter().map(|e| e.name.clone()).collect();
        prop_assert_eq!(before, after);
        prop_assert!(entries.windows(2).all(|w| group(&w[0]) <= group(&w[1])), "`..`, folders, files");
        if mode.key == SortKey::Name {
            for w in entries.windows(2).filter(|w| group(&w[0]) == group(&w[1])) {
                let ord = natural_cmp(&w[0].display, &w[1].display);
                prop_assert_ne!(ord, if mode.reverse { Ordering::Less } else { Ordering::Greater });
            }
        }
        if mode.key == SortKey::Size && !mode.reverse {
            for w in entries.windows(2).filter(|w| group(&w[0]) == group(&w[1])) {
                prop_assert!(w[0].size >= w[1].size, "largest first");
            }
        }
    }

    #[test]
    fn sorting_twice_changes_nothing(mut entries in listing(), mode in mode()) {
        // Unsorted and reversed flips whatever order it gets; the panel
        // always sorts the listing as the file system gave it.
        let mode = SortMode { reverse: mode.reverse && mode.key != SortKey::Unsorted, ..mode };
        sort_entries(&mut entries, mode);
        let once: Vec<_> = entries.iter().map(|e| e.name.clone()).collect();
        sort_entries(&mut entries, mode);
        let twice: Vec<_> = entries.iter().map(|e| e.name.clone()).collect();
        prop_assert_eq!(once, twice);
    }

    #[test]
    fn reversing_reverses_each_group(mut entries in listing(), key in 0..4usize) {
        // Unsorted reverses the file system order; the others reverse their
        // order, which is total because names are distinct.
        let key = SortKey::ALL[key];
        let mut reversed = entries.clone();
        sort_entries(&mut entries, SortMode { key, reverse: false });
        sort_entries(&mut reversed, SortMode { key, reverse: true });
        for g in 1..=2u8 {
            let mut forward: Vec<_> = entries.iter().filter(|e| group(e) == g).map(|e| e.name.clone()).collect();
            let backward: Vec<_> = reversed.iter().filter(|e| group(e) == g).map(|e| e.name.clone()).collect();
            if key == SortKey::Extension {
                // Equal extensions keep their names in the same direction.
                forward.sort();
                let mut backward = backward;
                backward.sort();
                prop_assert_eq!(forward, backward);
            } else {
                forward.reverse();
                prop_assert_eq!(forward, backward);
            }
        }
    }

    #[test]
    fn wildcards_match_like_the_reference(pattern in "[ab?*.]{0,6}", text in "[abAB.]{0,8}") {
        let expected = reference_match(&lower(&pattern), &lower(&text));
        prop_assert_eq!(wildcard_match(&pattern, &text), expected);
    }

    #[test]
    fn mask_lists(a in "[ab?*.]{1,4}", b in "[ab?*.]{1,4}", text in "[abAB.]{0,6}") {
        let either = wildcard_match(&a, &text) || wildcard_match(&b, &text);
        prop_assert_eq!(mask_match(&format!("{a},{b}"), &text), either || a == "*.*" || b == "*.*");
        prop_assert_eq!(mask_match(&format!("{a}; {b}"), &text), mask_match(&format!("{a},{b}"), &text));
        // An exclusion wins over an inclusion.
        prop_assert_eq!(
            MaskSet::new(&format!("{a}|{b}")).matches(&text),
            (wildcard_match(&a, &text) || a == "*.*") && !wildcard_match(&b, &text)
        );
        prop_assert!(mask_match("", &text) && mask_match("*", &text) && mask_match("*.*", &text));
    }

    #[test]
    fn a_name_starts_with_its_prefixes(text in "[a-zA-Z0-9._-]{1,10}", cut in 0usize..10) {
        let cut = cut.min(text.len());
        prop_assert!(prefix_match(&text[..cut], &text));
        prop_assert!(prefix_match(&text[..cut].to_uppercase(), &text), "case does not matter");
    }

    #[test]
    fn quick_search_finds_a_matching_entry(entries in listing(), pattern in "[aAbB0-9]{1,2}", start in 0usize..30) {
        let panel = panel_with(entries);
        let len = panel.entries().len();
        let start = if len == 0 { 0 } else { start % len };
        let any = panel.entries().iter().any(|e| !e.is_parent() && prefix_match(&pattern, &e.display));
        for forward in [true, false] {
            let found = panel.find_prefix(&pattern, start, forward);
            prop_assert_eq!(found.is_some(), any);
            if let Some(i) = found {
                prop_assert!(prefix_match(&pattern, &panel.entries()[i].display));
            }
        }
    }

    #[test]
    fn selection_rules(entries in listing(), masks in "[ab*?.]{1,3}", moves in proptest::collection::vec(0isize..6, 0..10)) {
        let mut panel = panel_with(entries);
        let files: HashSet<String> =
            panel.entries().iter().filter(|e| !e.is_parent() && !e.is_dir_like()).map(|e| e.display.clone()).collect();

        // Inverting twice gives the selection back, and only files change.
        panel.invert_selection();
        prop_assert_eq!(selected(&panel), files.clone());
        panel.invert_selection();
        prop_assert!(selected(&panel).is_empty());

        // Selecting by mask selects what matches, and deselecting undoes it.
        let count = panel.select_mask(&masks, true, false);
        let expected: HashSet<String> = files.iter().filter(|n| mask_match(&masks, n)).cloned().collect();
        prop_assert_eq!(count, expected.len());
        prop_assert_eq!(selected(&panel), expected);
        prop_assert_eq!(panel.select_mask(&masks, false, false), count);
        prop_assert!(selected(&panel).is_empty());

        // Insert twice on the same entry changes nothing; `..` is never selected.
        for step in moves {
            panel.move_cursor(step);
            panel.toggle_current();
            panel.toggle_current();
        }
        prop_assert!(selected(&panel).is_empty());
        panel.move_cursor(-1000);
        panel.toggle_current();
        prop_assert!(panel.entries().iter().filter(|e| e.is_parent()).all(|e| !panel.is_selected(e)));
        prop_assert!(panel.targets().iter().all(|e| !e.is_parent()));
    }
}
