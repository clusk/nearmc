//! Looking for text in a file: plain text in one or more encodings, hex
//! bytes, or a regular expression. Files are read in pieces, so any size
//! works; the first match is reported with its line.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use nearmc_core::{t, tf};
use nearmc_viewer::encoding::{self, ALL};
use nearmc_viewer::{Encoding, Needle};

use crate::criteria::{ContentQuery, Encodings};

/// Bytes read at a time.
const CHUNK: usize = 1 << 20;
/// What the encoding is guessed from.
const SAMPLE: usize = 64 * 1024;
/// A line longer than this is searched in pieces (a match across them is missed).
const LONGEST_LINE: usize = 8 << 20;
/// Text shown around a match.
const CONTEXT: usize = 240;

/// Where the first match in a file is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Byte position and length of the match.
    pub offset: u64,
    pub len: u64,
    /// Line of the match, from 1.
    pub line: u64,
    /// The line, shortened around the match.
    pub snippet: String,
    /// The encoding it was found in.
    pub encoding: Encoding,
}

enum Kind {
    /// Plain text or bytes; with `auto`, only the needle of the encoding
    /// each file seems to be in is used.
    Needles { needles: Vec<Needle>, auto: bool },
    /// `None`: the encoding each file seems to be in.
    Regex { regex: regex::bytes::Regex, encoding: Option<Encoding> },
}

/// A compiled content query.
pub struct Matcher {
    kind: Kind,
}

impl std::fmt::Debug for Matcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match &self.kind {
            Kind::Needles { needles, auto } => format!("{} needles, auto {auto}", needles.len()),
            Kind::Regex { regex, encoding } => format!("regex {regex}, {encoding:?}"),
        };
        f.debug_struct("Matcher").field("kind", &kind).finish()
    }
}

impl Matcher {
    /// # Errors
    /// A message for the user: an empty query, bad hex, a bad regular
    /// expression, or text the chosen encoding cannot hold.
    pub fn new(content: &ContentQuery) -> Result<Self, String> {
        let query = &content.query;
        if query.text.is_empty() {
            return Err(t!("Není co hledat", "Nothing to search for").to_string());
        }
        if content.regex && !query.hex {
            let pattern = if query.whole_words { format!(r"\b(?:{})\b", query.text) } else { query.text.clone() };
            let regex = regex::bytes::RegexBuilder::new(&pattern)
                .case_insensitive(!query.case_sensitive)
                .multi_line(true)
                .build()
                .map_err(|err| {
                    tf!("Chybný regulární výraz: {}", "Bad regular expression: {}", first_line(&err.to_string()))
                })?;
            let encoding = match content.encodings {
                Encodings::One(encoding) => Some(encoding),
                Encodings::Auto | Encodings::All => None,
            };
            return Ok(Self { kind: Kind::Regex { regex, encoding } });
        }
        if query.hex {
            return Ok(Self {
                kind: Kind::Needles { needles: vec![Needle::new(query, Encoding::Utf8)?], auto: false },
            });
        }
        let (needles, auto) = match content.encodings {
            Encodings::One(encoding) => (vec![Needle::new(query, encoding)?], false),
            Encodings::Auto => (ALL.iter().filter_map(|&e| Needle::new(query, e).ok()).collect(), true),
            Encodings::All => {
                let mut distinct: Vec<Needle> = Vec::new();
                for needle in ALL.iter().filter_map(|&e| Needle::new(query, e).ok()) {
                    if !distinct.iter().any(|n| n.same_as(&needle)) {
                        distinct.push(needle);
                    }
                }
                (distinct, false)
            }
        };
        if needles.is_empty() {
            return Err(tf!(
                "Text „{}“ nejde zapsat v žádném kódování",
                "Text “{}” cannot be written in any encoding",
                query.text
            ));
        }
        Ok(Self { kind: Kind::Needles { needles, auto } })
    }

    /// The first match in the file at `path`. `read` counts the bytes read;
    /// `cancel` stops early (as not found).
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn search_file(&self, path: &Path, read: &AtomicU64, cancel: &AtomicBool) -> io::Result<Option<Found>> {
        let mut reader = Reader { file: File::open(path)?, read, cancel, eof: false };
        let mut buf = Vec::with_capacity(CHUNK + 4096);
        reader.fill(&mut buf, CHUNK)?;
        let sample = &buf[..buf.len().min(SAMPLE)];
        let detected = encoding::detect(sample, reader.eof && buf.len() <= SAMPLE);
        // Binary files are searched as they are (ASCII text in them is found).
        let guess = if detected.binary { Encoding::Utf8 } else { detected.encoding };
        match &self.kind {
            Kind::Needles { needles, auto } => {
                let chosen: Vec<&Needle> = if *auto {
                    needles.iter().filter(|n| n.encoding() == guess).take(1).collect()
                } else {
                    needles.iter().collect()
                };
                if chosen.is_empty() {
                    return Ok(None);
                }
                search_needles(&chosen, &mut reader, buf)
            }
            Kind::Regex { regex, encoding } => search_regex(regex, encoding.unwrap_or(guess), &mut reader, buf),
        }
    }
}

struct Reader<'a> {
    file: File,
    read: &'a AtomicU64,
    cancel: &'a AtomicBool,
    eof: bool,
}

impl Reader<'_> {
    /// Appends up to `want` bytes to `buf`.
    fn fill(&mut self, buf: &mut Vec<u8>, want: usize) -> io::Result<()> {
        let start = buf.len();
        buf.resize(start + want, 0);
        let mut got = 0;
        while got < want {
            match self.file.read(&mut buf[start + got..]) {
                Ok(0) => {
                    self.eof = true;
                    break;
                }
                Ok(n) => got += n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => {
                    buf.truncate(start + got);
                    return Err(err);
                }
            }
        }
        buf.truncate(start + got);
        self.read.fetch_add(got as u64, Ordering::Relaxed);
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

fn search_needles(needles: &[&Needle], reader: &mut Reader<'_>, mut buf: Vec<u8>) -> io::Result<Option<Found>> {
    let extra = needles.iter().map(|n| n.longest()).max().unwrap_or(0) + 4;
    let mut base = 0u64;
    let mut from = 0;
    let mut lines = 0u64;
    loop {
        // Not at the end, a match must leave room to be read whole.
        let to = if reader.eof { buf.len() } else { buf.len().saturating_sub(extra) };
        let best = needles
            .iter()
            .filter_map(|n| n.find(&buf, from, to, base).map(|(i, len)| (i, len, n.encoding())))
            .min_by_key(|&(i, ..)| i);
        if let Some((i, len, encoding)) = best {
            let line = lines + count_lines(&buf[..i], encoding, base) + 1;
            let snippet = snippet(&buf, i, len, encoding);
            return Ok(Some(Found { offset: base + i as u64, len: len as u64, line, snippet, encoding }));
        }
        if reader.eof || reader.cancelled() {
            return Ok(None);
        }
        // Keep what is not searched yet, and a little before it for word bounds.
        let keep = to.saturating_sub(4);
        let encoding = needles.first().map_or(Encoding::Utf8, |n| n.encoding());
        lines += count_lines(&buf[..keep], encoding, base);
        buf.drain(..keep);
        base += keep as u64;
        from = to - keep;
        reader.fill(&mut buf, CHUNK)?;
    }
}

fn search_regex(
    regex: &regex::bytes::Regex,
    encoding: Encoding,
    reader: &mut Reader<'_>,
    mut buf: Vec<u8>,
) -> io::Result<Option<Found>> {
    let unit = usize::try_from(encoding.unit()).unwrap_or(1);
    let mut base = 0u64;
    let mut lines = 0u64;
    loop {
        // Whole lines only, so that `^`, `$` and matches stay within them.
        let cut = if reader.eof {
            buf.len()
        } else {
            match last_newline(&buf, encoding) {
                Some(end) => end,
                None if buf.len() >= LONGEST_LINE => buf.len() - buf.len() % unit,
                None => {
                    if reader.cancelled() {
                        return Ok(None);
                    }
                    reader.fill(&mut buf, CHUNK)?;
                    continue;
                }
            }
        };
        let piece = &buf[..cut];
        let found = if encoding == Encoding::Utf8 {
            regex.find(piece).map(|m| {
                let line = lines + count_lines(&piece[..m.start()], encoding, base) + 1;
                let snippet = snippet(piece, m.start(), m.len(), encoding);
                Found { offset: base + m.start() as u64, len: m.len() as u64, line, snippet, encoding }
            })
        } else {
            let text = encoding.decode_all(piece);
            regex.find(text.as_bytes()).map(|m| {
                let before = &text[..m.start()];
                let width = |s: &str| s.chars().map(|c| encoding.encode(c).map_or(unit, |b| b.len())).sum::<usize>();
                let start = width(before);
                let len = width(&text[m.start()..m.end()]);
                let line = lines + before.matches('\n').count() as u64 + 1;
                let snippet = snippet(text.as_bytes(), m.start(), m.len(), Encoding::Utf8);
                Found { offset: base + start as u64, len: len as u64, line, snippet, encoding }
            })
        };
        if found.is_some() || reader.eof || reader.cancelled() {
            return Ok(found);
        }
        lines += count_lines(piece, encoding, base);
        buf.drain(..cut);
        base += cut as u64;
        reader.fill(&mut buf, CHUNK)?;
    }
}

/// Where the last line in `buf` ends (just after its line feed).
fn last_newline(buf: &[u8], encoding: Encoding) -> Option<usize> {
    match encoding {
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let even = buf.len() - buf.len() % 2;
            let pair: [u8; 2] = if encoding == Encoding::Utf16Le { [b'\n', 0] } else { [0, b'\n'] };
            (0..even / 2).rev().map(|k| k * 2).find(|&i| buf[i..i + 2] == pair).map(|i| i + 2)
        }
        _ => memchr::memrchr(b'\n', buf).map(|i| i + 1),
    }
}

/// Line feeds in `data`, which starts at file position `base`.
fn count_lines(data: &[u8], encoding: Encoding, base: u64) -> u64 {
    match encoding {
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let low = usize::from(encoding == Encoding::Utf16Be);
            memchr::memchr_iter(b'\n', data)
                .filter(|&i| {
                    // The line feed byte must be the right half of an aligned unit.
                    (base + i as u64) % 2 == low as u64 && {
                        let other = if low == 0 { i + 1 } else { i.wrapping_sub(1) };
                        data.get(other) == Some(&0)
                    }
                })
                .count() as u64
        }
        _ => memchr::memchr_iter(b'\n', data).count() as u64,
    }
}

/// The line around the match at `data[at..at + len]`, shortened.
fn snippet(data: &[u8], at: usize, len: usize, encoding: Encoding) -> String {
    let unit = usize::try_from(encoding.unit()).unwrap_or(1);
    let back = at.min(CONTEXT) / unit * unit;
    let end = (at + len + CONTEXT).min(data.len());
    let before = encoding.decode_all(&data[at - back..at]);
    let after = encoding.decode_all(&data[at..end]);
    let before = before.rsplit('\n').next().unwrap_or("");
    let after = after.split('\n').next().unwrap_or("");
    let clean = |s: &str| s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let (before, after) = (clean(before), clean(after));
    // Some context before the match, the rest after it.
    let before = before.trim_start();
    let skip = before.chars().count().saturating_sub(30);
    let mut text =
        if skip > 0 { format!("…{}", before.chars().skip(skip).collect::<String>()) } else { before.to_string() };
    text.push_str(after.trim_end());
    text
}

/// The reason in a regex error ("unclosed group"), without the drawing.
fn first_line(text: &str) -> &str {
    text.lines()
        .rev()
        .find_map(|l| l.trim_start().strip_prefix("error:"))
        .map_or_else(|| text.lines().next().unwrap_or(""), str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nearmc_viewer::Query;
    use std::io::Write;

    fn query(text: &str) -> ContentQuery {
        ContentQuery {
            query: Query { text: text.to_string(), ..Query::default() },
            regex: false,
            encodings: Encodings::Auto,
        }
    }

    fn search(matcher: &Matcher, data: &[u8]) -> Option<Found> {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(data).unwrap();
        let read = AtomicU64::new(0);
        matcher.search_file(file.path(), &read, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn plain_text_with_line_and_snippet() {
        let matcher = Matcher::new(&query("žluťoučký")).unwrap();
        let found = search(&matcher, "první\ndruhý\n  kůň je ŽLUŤOUČKÝ a\ttak\n".as_bytes()).unwrap();
        assert_eq!(found.line, 3);
        assert_eq!(found.snippet, "kůň je ŽLUŤOUČKÝ a tak");
        assert_eq!(found.offset, "první\ndruhý\n  kůň je ".len() as u64);
        assert_eq!(search(&matcher, b"nic"), None);
    }

    #[test]
    fn encodings_are_guessed_or_all_are_tried() {
        // "žluťoučký kůň" in Windows-1250, in a file long enough to guess it.
        let mut cp1250 =
            b"Pr\xedli\x9a \x9elu\x9dou\xe8k\xfd k\xf9\xf2 \xfap\xecl \xef\xe1belsk\xe9 \xf3dy.\n".repeat(20);
        cp1250.extend_from_slice(b"hledany \x9elu\x9dou\xe8k\xfd text\n");
        let auto = Matcher::new(&query("hledany žluťoučký")).unwrap();
        let found = search(&auto, &cp1250).unwrap();
        assert_eq!(found.encoding.name(), "Windows-1250");
        assert_eq!(found.line, 21);
        let utf8_only = ContentQuery { encodings: Encodings::One(Encoding::Utf8), ..query("hledany žluťoučký") };
        assert_eq!(search(&Matcher::new(&utf8_only).unwrap(), &cp1250), None);
        let all = ContentQuery { encodings: Encodings::All, ..query("hledany žluťoučký") };
        assert!(search(&Matcher::new(&all).unwrap(), &cp1250).is_some());
        let utf16: Vec<u8> = "\u{feff}řádek\nhledaný text\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let found = search(&Matcher::new(&query("HLEDANÝ")).unwrap(), &utf16).unwrap();
        assert_eq!((found.line, found.encoding), (2, Encoding::Utf16Le));
        assert_eq!(found.snippet, "hledaný text");
    }

    #[test]
    fn hex_and_matches_across_chunks() {
        let mut data = vec![b'x'; CHUNK + 100];
        data[CHUNK - 2..CHUNK + 2].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        let hex =
            ContentQuery { query: Query { text: "de ad be ef".into(), hex: true, ..Query::default() }, ..query("") };
        let found = search(&Matcher::new(&hex).unwrap(), &data).unwrap();
        assert_eq!(found.offset, CHUNK as u64 - 2);
        let mut text = "řádek\n".repeat(CHUNK / 7);
        text.push_str("tady je CÍL\n");
        let found = search(&Matcher::new(&query("cíl")).unwrap(), text.as_bytes()).unwrap();
        assert_eq!(found.line, (CHUNK / 7 + 1) as u64);
        assert!(Matcher::new(&query("")).is_err());
    }

    #[test]
    fn regular_expressions() {
        let regex = |text: &str| ContentQuery { regex: true, ..query(text) };
        let matcher = Matcher::new(&regex(r"fn \w+\(")).unwrap();
        let found = search(&matcher, b"// x\nstruct A;\npub FN start() {}\n").unwrap();
        assert_eq!((found.line, found.offset, found.len), (3, 19, 9));
        let anchored = Matcher::new(&regex(r"^konec$")).unwrap();
        assert_eq!(search(&anchored, b"nekonec\nkonec\n").map(|f| f.line), Some(2));
        let mut cp1250 = b"\x9elu\x9dou\xe8k\xfd k\xf9\xf2 \xfap\xecl \xef\xe1belsk\xe9 \xf3dy\n".repeat(30);
        cp1250.extend_from_slice(b"cena: 120 K\xe8\n");
        let found = search(&Matcher::new(&regex(r"\d+ kč")).unwrap(), &cp1250).unwrap();
        assert_eq!(found.snippet, "cena: 120 Kč");
        assert_eq!(found.len, 6);
        assert!(Matcher::new(&regex("(neuzavřená")).unwrap_err().starts_with("Chybný regulární výraz"));
        let words = ContentQuery { query: Query { whole_words: true, ..regex("kot").query }, ..regex("kot") };
        assert_eq!(search(&Matcher::new(&words).unwrap(), b"kotel\nkot\n").map(|f| f.line), Some(2));
    }
}
