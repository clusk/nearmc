//! Searching for text or bytes, a piece at a time so that the interface
//! stays responsive on files of any size.

use std::time::{Duration, Instant};

use nearmc_core::{t, tf};

use crate::encoding::Encoding;
use crate::source::Source;

/// What to look for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "the check boxes of the search dialog")]
pub struct Query {
    pub text: String,
    /// `text` is hex bytes (`48 65 6C`).
    pub hex: bool,
    pub case_sensitive: bool,
    pub whole_words: bool,
    pub backward: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Start and end of the match.
    Found(u64, u64),
    NotFound,
}

/// A query compiled for one encoding: for every character the byte
/// sequences that match it (both cases unless case sensitive).
pub(crate) struct Pattern {
    units: Vec<Vec<Vec<u8>>>,
    /// Bytes a match can start with.
    first: [bool; 256],
    /// The same as a list.
    firsts: Vec<u8>,
    /// Matches start at multiples of this (2 in UTF-16).
    align: u64,
    whole_words: bool,
    encoding: Encoding,
    /// The longest a match can be.
    longest: usize,
}

impl Pattern {
    pub(crate) fn new(query: &Query, encoding: Encoding) -> Result<Self, String> {
        let units: Vec<Vec<Vec<u8>>> = if query.hex {
            parse_hex(&query.text)?.into_iter().map(|b| vec![vec![b]]).collect()
        } else {
            query
                .text
                .chars()
                .map(|c| {
                    let mut variants = vec![c];
                    if !query.case_sensitive {
                        variants.extend(single(c.to_lowercase()));
                        variants.extend(single(c.to_uppercase()));
                    }
                    let mut encoded: Vec<Vec<u8>> = variants.into_iter().filter_map(|v| encoding.encode(v)).collect();
                    encoded.dedup();
                    if encoded.is_empty() {
                        Err(tf!("Znak „{c}“ v kódování {} není", "Character “{c}” is not in {}", encoding.name()))
                    } else {
                        Ok(encoded)
                    }
                })
                .collect::<Result<_, _>>()?
        };
        if units.is_empty() {
            return Err(t!("Není co hledat", "Nothing to search for").to_string());
        }
        let mut first = [false; 256];
        for variant in &units[0] {
            if let Some(&b) = variant.first() {
                first[usize::from(b)] = true;
            }
        }
        let firsts = (0..=255).filter(|&b| first[usize::from(b)]).collect();
        let longest = units.iter().map(|u| u.iter().map(Vec::len).max().unwrap_or(0)).sum();
        let align = if query.hex { 1 } else { encoding.unit() };
        Ok(Self { units, first, firsts, align, whole_words: query.whole_words && !query.hex, encoding, longest })
    }

    /// Length of a match at `data[i..]`.
    fn match_at(&self, data: &[u8], i: usize) -> Option<usize> {
        let mut j = i;
        for unit in &self.units {
            let rest = &data[j..];
            let variant = unit.iter().find(|v| rest.starts_with(v))?;
            j += variant.len();
        }
        Some(j - i)
    }

    fn is_word(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    /// Whether the match `data[i..i + len]` stands as a whole word.
    fn bounded(&self, data: &[u8], i: usize, len: usize) -> bool {
        if i > 0 {
            let back = self.encoding.back(&data[..i]).min(i);
            if Self::is_word(self.encoding.decode(&data[i - back..]).0) {
                return false;
            }
        }
        let end = i + len;
        end >= data.len() || !Self::is_word(self.encoding.decode(&data[end..]).0)
    }

    /// A match starting in `data[from..to]`, the first one or (backward)
    /// the last one; `base` is the file position of `data[0]`.
    fn find(&self, data: &[u8], from: usize, to: usize, base: u64, backward: bool) -> Option<(usize, usize)> {
        let check = |i: usize| {
            if !(base + i as u64).is_multiple_of(self.align) {
                return None;
            }
            let len = self.match_at(data, i)?;
            (!self.whole_words || self.bounded(data, i, len)).then_some((i, len))
        };
        let hay = &data[from..to];
        // Candidates by the first byte: memchr finds up to three kinds fast.
        match (self.firsts.as_slice(), backward) {
            ([a], false) => memchr::memchr_iter(*a, hay).find_map(|i| check(from + i)),
            ([a], true) => memchr::memrchr_iter(*a, hay).find_map(|i| check(from + i)),
            ([a, b], false) => memchr::memchr2_iter(*a, *b, hay).find_map(|i| check(from + i)),
            ([a, b], true) => memchr::memchr2_iter(*a, *b, hay).rev().find_map(|i| check(from + i)),
            ([a, b, c], false) => memchr::memchr3_iter(*a, *b, *c, hay).find_map(|i| check(from + i)),
            ([a, b, c], true) => memchr::memchr3_iter(*a, *b, *c, hay).rev().find_map(|i| check(from + i)),
            (_, false) => (from..to).filter(|&i| self.first[usize::from(data[i])]).find_map(check),
            (_, true) => (from..to).rev().filter(|&i| self.first[usize::from(data[i])]).find_map(check),
        }
    }
}

/// A query compiled for one encoding, for searching in byte slices (the
/// file search reads files itself).
pub struct Needle(Pattern);

impl Needle {
    /// # Errors
    /// When the query is empty, bad hex, or has a character the encoding
    /// lacks.
    pub fn new(query: &Query, encoding: Encoding) -> Result<Self, String> {
        Pattern::new(query, encoding).map(Self)
    }

    /// The first match starting in `data[from..to]`, as (start, length).
    /// It may run past `to`; whole words are judged within `data`. `base`
    /// is the file position of `data[0]` (UTF-16 matches are aligned).
    #[must_use]
    pub fn find(&self, data: &[u8], from: usize, to: usize, base: u64) -> Option<(usize, usize)> {
        self.0.find(data, from, to.min(data.len()), base, false)
    }

    /// The most bytes a match can take.
    #[must_use]
    pub const fn longest(&self) -> usize {
        self.0.longest
    }

    #[must_use]
    pub const fn encoding(&self) -> Encoding {
        self.0.encoding
    }

    /// Matches exactly the same bytes as `other` (searching both is waste).
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        self.0.units == other.0.units && self.0.align == other.0.align && self.0.whole_words == other.0.whole_words
    }
}

/// The one character a case mapping gives, if it gives one.
fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

fn parse_hex(text: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<u8> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(16).and_then(|d| u8::try_from(d).ok()))
        .collect::<Option<_>>()
        .ok_or_else(|| {
            t!("Šestnáctkový zápis smí mít jen číslice 0–9 a A–F", "Hex may only contain digits 0–9 and A–F")
                .to_string()
        })?;
    if !digits.len().is_multiple_of(2) {
        return Err(t!("Šestnáctkový zápis potřebuje dvě číslice na bajt", "Hex needs two digits per byte").to_string());
    }
    Ok(digits.chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect())
}

/// Bytes searched in one go.
const WINDOW: u64 = 1 << 20;

/// A search in progress.
pub(crate) struct Search {
    pattern: Pattern,
    backward: bool,
    /// Forward: where the next window starts; backward: where it ends.
    next: u64,
    /// Where the search started, for the progress.
    from: u64,
    /// The search does not go before this (a byte order mark).
    origin: u64,
}

impl Search {
    pub(crate) const fn new(pattern: Pattern, from: u64, backward: bool, origin: u64) -> Self {
        Self { pattern, backward, next: from, from, origin }
    }

    /// How far the search got, 0 to 1.
    #[allow(clippy::cast_precision_loss, reason = "a fraction for the status line")]
    pub(crate) fn progress(&self, len: u64) -> f64 {
        let (done, total) = if self.backward {
            (self.from.saturating_sub(self.next), self.from.saturating_sub(self.origin))
        } else {
            (self.next.saturating_sub(self.from), len.saturating_sub(self.from))
        };
        if total == 0 { 1.0 } else { done as f64 / total as f64 }
    }

    /// Searches until a match, the end, or `budget` running out (`None`).
    pub(crate) fn step(&mut self, src: &mut Source, budget: Duration) -> Option<Outcome> {
        let started = Instant::now();
        let extra = self.pattern.longest + 4;
        loop {
            let len = src.len();
            let (start, end) = if self.backward {
                if self.next <= self.origin {
                    return Some(Outcome::NotFound);
                }
                (self.next.saturating_sub(WINDOW).max(self.origin), self.next.min(len))
            } else {
                if self.next >= len {
                    return Some(Outcome::NotFound);
                }
                (self.next, (self.next + WINDOW).min(len))
            };
            // A few bytes before the window tell where words begin.
            let pre = start.min(4);
            let core = usize::try_from(end - start).unwrap_or(0);
            let data = src.read(start - pre, usize::try_from(pre).unwrap_or(0) + core + extra);
            let from = usize::try_from(pre).unwrap_or(0);
            let to = (from + core).min(data.len());
            if let Some((i, len)) = self.pattern.find(&data, from, to, start - pre, self.backward) {
                let at = start - pre + i as u64;
                return Some(Outcome::Found(at, at + len as u64));
            }
            self.next = if self.backward { start } else { end };
            if started.elapsed() >= budget {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables;

    fn run(data: &[u8], query: &Query, encoding: Encoding, from: u64) -> Outcome {
        let mut src = Source::memory(data);
        let pattern = Pattern::new(query, encoding).unwrap();
        let mut search = Search::new(pattern, from, query.backward, 0);
        loop {
            if let Some(outcome) = search.step(&mut src, Duration::from_millis(50)) {
                return outcome;
            }
        }
    }

    fn text(text: &str) -> Query {
        Query { text: text.to_string(), ..Query::default() }
    }

    #[test]
    fn finds_text_ignoring_case() {
        let data = "Řeka teče. ŘEKA. řeka".as_bytes();
        assert_eq!(run(data, &text("řeka"), Encoding::Utf8, 0), Outcome::Found(0, 5));
        assert_eq!(run(data, &text("řeka"), Encoding::Utf8, 1), Outcome::Found(13, 18));
        let exact = Query { case_sensitive: true, ..text("řeka") };
        assert_eq!(run(data, &exact, Encoding::Utf8, 0), Outcome::Found(20, 25));
        let back = Query { backward: true, ..text("řeka") };
        assert_eq!(run(data, &back, Encoding::Utf8, 20), Outcome::Found(13, 18));
        assert_eq!(run(data, &back, Encoding::Utf8, 0), Outcome::NotFound);
    }

    #[test]
    fn whole_words_and_code_pages() {
        let data: Vec<u8> = b"kotel kot kotva".to_vec();
        let words = Query { whole_words: true, ..text("kot") };
        assert_eq!(run(&data, &words, Encoding::Utf8, 0), Outcome::Found(6, 9));
        let cp = Encoding::Single(&tables::WINDOWS_1250);
        let data = [b'x', 0x9E, b'l', b'u', 0x9D];
        assert_eq!(run(&data, &text("ŽLUŤ"), cp, 0), Outcome::Found(1, 5));
        assert!(Pattern::new(&text("ж"), cp).is_err());
    }

    #[test]
    fn utf16_matches_are_aligned() {
        // "ab" is 61 00 62 00; U+6200 (00 62) sits across the two units.
        let data: Vec<u8> = "ab".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let exact = Query { case_sensitive: true, ..text("\u{6200}") };
        assert_eq!(run(&data, &exact, Encoding::Utf16Le, 0), Outcome::NotFound);
        assert_eq!(run(&data, &text("B"), Encoding::Utf16Le, 1), Outcome::Found(2, 4));
    }

    #[test]
    fn needles_find_in_slices() {
        let needle = Needle::new(&text("kot"), Encoding::Utf8).unwrap();
        assert_eq!(needle.find(b"kotel KOT", 1, 9, 0), Some((6, 3)));
        assert_eq!(needle.find(b"kotel KOT", 1, 5, 0), None);
        let cp = Needle::new(&text("kot"), Encoding::Single(&tables::WINDOWS_1250)).unwrap();
        assert!(needle.same_as(&cp), "plain ASCII is the same in both");
        let accented = Needle::new(&text("žluť"), Encoding::Utf8).unwrap();
        assert!(!accented.same_as(&Needle::new(&text("žluť"), Encoding::Single(&tables::WINDOWS_1250)).unwrap()));
        assert_eq!(accented.longest(), 6);
    }

    #[test]
    fn hex_and_matches_across_windows() {
        let mut data = vec![0u8; usize::try_from(WINDOW).unwrap() + 10];
        let at = usize::try_from(WINDOW).unwrap() - 2;
        data[at..at + 4].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        let hex = Query { text: "de ad be ef".to_string(), hex: true, ..Query::default() };
        assert_eq!(run(&data, &hex, Encoding::Utf8, 0), Outcome::Found(at as u64, at as u64 + 4));
        let back = Query { backward: true, ..hex };
        assert_eq!(run(&data, &back, Encoding::Utf8, data.len() as u64), Outcome::Found(at as u64, at as u64 + 4));
        assert!(Pattern::new(&Query { text: "abc".into(), hex: true, ..Query::default() }, Encoding::Utf8).is_err());
        assert!(Pattern::new(&Query { text: "zz".into(), hex: true, ..Query::default() }, Encoding::Utf8).is_err());
    }

    /// `text` in `encoding` (every character must be expressible).
    fn encoded(text: &str, encoding: Encoding) -> Vec<u8> {
        text.chars().flat_map(|c| encoding.encode(c).unwrap()).collect()
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig { cases: 64, ..Default::default() })]

        /// A match is found wherever it lies, also across the edge of the
        /// window searched in one go, forward and backward, in every kind
        /// of encoding.
        #[test]
        fn matches_across_windows(
            needle in "[aBčŘ]{1,6}",
            // Characters before the window edge where the match starts.
            shift in 0usize..12,
            encoding in 0usize..4,
            case in proptest::bool::ANY,
            words in proptest::bool::ANY,
        ) {
            let encoding = [
                Encoding::Utf8,
                Encoding::Utf16Le,
                Encoding::Utf16Be,
                Encoding::Single(&tables::WINDOWS_1250),
            ][encoding];
            let unit = usize::try_from(encoding.unit()).unwrap();
            let window = usize::try_from(WINDOW).unwrap();
            let gap = if words { " " } else { "x" };
            let before = window / unit - shift - 1;
            let filler = encoded("x", encoding);
            let mut data = filler.repeat(before);
            data.extend(encoded(&format!("{gap}{needle}{gap}"), encoding));
            data.extend(filler.repeat(40));
            let at = (filler.len() * before + encoded(gap, encoding).len()) as u64;
            let len = encoded(&needle, encoding).len() as u64;
            let query = Query {
                text: if case { needle.to_uppercase() } else { needle.clone() },
                whole_words: words,
                ..Query::default()
            };
            proptest::prop_assert_eq!(run(&data, &query, encoding, 0), Outcome::Found(at, at + len));
            let back = Query { backward: true, ..query.clone() };
            proptest::prop_assert_eq!(run(&data, &back, encoding, data.len() as u64), Outcome::Found(at, at + len));
            // Not found past it.
            proptest::prop_assert_eq!(run(&data, &query, encoding, at + encoding.unit()), Outcome::NotFound);
            proptest::prop_assert_eq!(run(&data, &back, encoding, at), Outcome::NotFound);
            // Glued to letters, it is no whole word.
            if !words {
                let whole = Query { whole_words: true, ..query };
                proptest::prop_assert_eq!(run(&data, &whole, encoding, 0), Outcome::NotFound);
            }
        }
    }
}
