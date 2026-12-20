//! Text encodings: UTF-8, UTF-16 and single-byte code pages, with a guess
//! of which one a file uses.

use crate::tables;

/// A code page with one byte per character; bytes below 0x80 are ASCII.
#[derive(Debug, PartialEq, Eq)]
pub struct SingleByte {
    pub name: &'static str,
    pub description: &'static str,
    pub description_en: &'static str,
    /// Characters of bytes 0x80–0xFF.
    pub high: [char; 128],
}

impl SingleByte {
    #[must_use]
    pub const fn char(&self, byte: u8) -> char {
        if byte < 0x80 { byte as char } else { self.high[(byte - 0x80) as usize] }
    }

    fn byte(&self, c: char) -> Option<u8> {
        if c.is_ascii() {
            return u8::try_from(c).ok();
        }
        if c == char::REPLACEMENT_CHARACTER {
            return None;
        }
        let index = self.high.iter().position(|&h| h == c)?;
        u8::try_from(0x80 + index).ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Single(&'static SingleByte),
}

/// Every encoding, in the order the menu lists them.
pub const ALL: [Encoding; 13] = [
    Encoding::Utf8,
    Encoding::Utf16Le,
    Encoding::Utf16Be,
    Encoding::Single(&tables::WINDOWS_1250),
    Encoding::Single(&tables::ISO_8859_2),
    Encoding::Single(&tables::CP852),
    Encoding::Single(&tables::WINDOWS_1252),
    Encoding::Single(&tables::ISO_8859_1),
    Encoding::Single(&tables::ISO_8859_15),
    Encoding::Single(&tables::WINDOWS_1251),
    Encoding::Single(&tables::KOI8_R),
    Encoding::Single(&tables::CP866),
    Encoding::Single(&tables::CP437),
];

/// Candidates for text that is not UTF-8; on a tie the first one wins.
const GUESSES: [&SingleByte; 10] = [
    &tables::WINDOWS_1250,
    &tables::ISO_8859_2,
    &tables::CP852,
    &tables::WINDOWS_1252,
    &tables::ISO_8859_15,
    &tables::ISO_8859_1,
    &tables::WINDOWS_1251,
    &tables::KOI8_R,
    &tables::CP866,
    &tables::CP437,
];

impl Encoding {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Single(table) => table.name,
        }
    }

    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Utf8 => "Unicode",
            Self::Utf16Le | Self::Utf16Be => nearmc_core::t!("Unicode, 2 bajty", "Unicode, 2 bytes"),
            Self::Single(table) => nearmc_core::t!(table.description, table.description_en),
        }
    }

    /// Size of a code unit: characters start at multiples of it.
    #[must_use]
    pub const fn unit(self) -> u64 {
        match self {
            Self::Utf16Le | Self::Utf16Be => 2,
            _ => 1,
        }
    }

    /// The character at the start of `bytes` and its length in bytes;
    /// U+FFFD for bytes that do not form one. `bytes` must not be empty.
    #[must_use]
    pub fn decode(self, bytes: &[u8]) -> (char, usize) {
        const BAD: char = char::REPLACEMENT_CHARACTER;
        let Some(&first) = bytes.first() else { return (BAD, 1) };
        match self {
            Self::Single(table) => (table.char(first), 1),
            Self::Utf8 => {
                if first < 0x80 {
                    return (first as char, 1);
                }
                let len = match first {
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    0xF0..=0xF4 => 4,
                    _ => return (BAD, 1),
                };
                bytes
                    .get(..len)
                    .and_then(|seq| std::str::from_utf8(seq).ok())
                    .and_then(|s| s.chars().next())
                    .map_or((BAD, 1), |c| (c, len))
            }
            Self::Utf16Le | Self::Utf16Be => {
                let unit = |i: usize| {
                    let pair = [*bytes.get(i)?, *bytes.get(i + 1)?];
                    Some(if self == Self::Utf16Le { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) })
                };
                let Some(high) = unit(0) else { return (BAD, bytes.len()) };
                if (0xD800..0xDC00).contains(&high) {
                    if let Some(low) = unit(2)
                        && (0xDC00..0xE000).contains(&low)
                    {
                        let code = 0x10000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                        return (char::from_u32(code).unwrap_or(BAD), 4);
                    }
                    return (BAD, 2);
                }
                (char::from_u32(u32::from(high)).unwrap_or(BAD), 2)
            }
        }
    }

    /// Decodes `bytes` into text; broken sequences become U+FFFD.
    #[must_use]
    pub fn decode_all(self, bytes: &[u8]) -> String {
        if self == Self::Utf8 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut out = String::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let (c, n) = self.decode(&bytes[i..]);
            out.push(c);
            i += n.max(1);
        }
        out
    }

    /// Whether `bytes` start with a line feed.
    #[must_use]
    pub fn is_newline(self, bytes: &[u8]) -> bool {
        match self {
            Self::Utf16Le => bytes.starts_with(&[b'\n', 0]),
            Self::Utf16Be => bytes.starts_with(&[0, b'\n']),
            _ => bytes.first() == Some(&b'\n'),
        }
    }

    /// The bytes of `c`, or `None` when the encoding cannot express it.
    #[must_use]
    pub fn encode(self, c: char) -> Option<Vec<u8>> {
        match self {
            Self::Utf8 => Some(c.encode_utf8(&mut [0; 4]).as_bytes().to_vec()),
            Self::Utf16Le | Self::Utf16Be => {
                let mut units = [0; 2];
                let units = c.encode_utf16(&mut units);
                Some(
                    units
                        .iter()
                        .flat_map(|u| if self == Self::Utf16Le { u.to_le_bytes() } else { u.to_be_bytes() })
                        .collect(),
                )
            }
            Self::Single(table) => table.byte(c).map(|b| vec![b]),
        }
    }

    /// How many bytes back from the end of `before` the last character
    /// starts.
    #[must_use]
    pub fn back(self, before: &[u8]) -> usize {
        match self {
            Self::Single(_) => 1,
            Self::Utf8 => {
                let continuation = before.iter().rev().take(3).take_while(|&&b| b & 0xC0 == 0x80).count();
                continuation + 1
            }
            Self::Utf16Le | Self::Utf16Be => {
                let n = before.len();
                if n >= 4 {
                    let (char, len) = self.decode(&before[n - 4..]);
                    if len == 4 && char != char::REPLACEMENT_CHARACTER {
                        return 4;
                    }
                }
                2
            }
        }
    }
}

/// What a file looks like from its first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Detection {
    pub encoding: Encoding,
    /// Length of a byte order mark at the start.
    pub bom: u64,
    /// Not text: better shown in hex.
    pub binary: bool,
}

/// Guesses the encoding from `sample`, the start of a file; `complete`
/// when the sample is the whole file.
#[must_use]
pub fn detect(sample: &[u8], complete: bool) -> Detection {
    let text = |encoding, bom| Detection { encoding, bom, binary: false };
    if sample.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return text(Encoding::Utf8, 3);
    }
    if sample.starts_with(&[0xFF, 0xFE]) {
        return text(Encoding::Utf16Le, 2);
    }
    if sample.starts_with(&[0xFE, 0xFF]) {
        return text(Encoding::Utf16Be, 2);
    }
    if let Some(encoding) = utf16_without_bom(sample) {
        return text(encoding, 0);
    }
    let controls = sample.iter().filter(|&&b| matches!(b, 0..=8 | 0x0E..=0x1A | 0x1C..=0x1F)).count();
    if sample.contains(&0) || controls * 50 > sample.len() {
        return Detection { encoding: Encoding::Utf8, bom: 0, binary: true };
    }
    let utf8 = match std::str::from_utf8(sample) {
        Ok(_) => true,
        // Cut in the middle of a character at the end of the sample.
        Err(err) => err.error_len().is_none() && !complete && err.valid_up_to() + 4 > sample.len(),
    };
    if utf8 {
        return text(Encoding::Utf8, 0);
    }
    let mut best = (i64::MIN, GUESSES[0]);
    for table in GUESSES {
        let score = score(table, sample);
        if score > best.0 {
            best = (score, table);
        }
    }
    text(Encoding::Single(best.1), 0)
}

/// UTF-16 text without a byte order mark: mostly ASCII, so every other
/// byte is zero.
fn utf16_without_bom(sample: &[u8]) -> Option<Encoding> {
    let pairs = sample.len().min(4096) / 2;
    if pairs < 8 {
        return None;
    }
    let (mut even, mut odd) = (0, 0);
    for pair in sample.as_chunks::<2>().0.iter().take(pairs) {
        even += usize::from(pair[0] == 0);
        odd += usize::from(pair[1] == 0);
    }
    if odd * 3 > pairs * 2 && even * 20 < pairs {
        Some(Encoding::Utf16Le)
    } else if even * 3 > pairs * 2 && odd * 20 < pairs {
        Some(Encoding::Utf16Be)
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Cyrillic,
    Other,
}

fn script(c: char) -> Script {
    match c {
        '\0'..='\u{24F}' | '\u{1E00}'..='\u{1EFF}' => Script::Latin,
        '\u{400}'..='\u{4FF}' => Script::Cyrillic,
        _ => Script::Other,
    }
}

/// How much `sample` looks like text in `table`: letters that fit
/// between their neighbours score, undefined bytes and control
/// characters cost a lot.
fn score(table: &SingleByte, sample: &[u8]) -> i64 {
    let mut total = 0;
    let mut prev = ' ';
    for &byte in sample {
        let c = table.char(byte);
        if byte >= 0x80 {
            total += weight(c, prev);
        } else if c.is_alphabetic() && prev as u32 >= 0x80 && prev.is_alphabetic() && script(prev) != Script::Latin {
            // A Latin letter right after a high letter of another script.
            total -= 5;
        }
        prev = c;
    }
    total
}

fn weight(c: char, prev: char) -> i64 {
    if c == char::REPLACEMENT_CHARACTER {
        return -20;
    }
    if ('\u{80}'..='\u{9F}').contains(&c) {
        return -10;
    }
    if !c.is_alphabetic() {
        return match c {
            '„' | '“' | '”' | '‚' | '‘' | '’' | '–' | '—' | '…' | '\u{A0}' | '«' | '»' | '°' | '§' | '€' | '×' => {
                0
            }
            '\u{2500}'..='\u{259F}' => -1,
            _ => -2,
        };
    }
    let mut weight = 1;
    if "áéíýúůčřšžěÁÉÍÝÚŮČŘŠŽĚ".contains(c) {
        weight += 3;
    } else if "ďťňóĎŤŇÓоеаинтсрвлОЕАИНТСРВЛ".contains(c) {
        weight += 2;
    } else if "ľĺŕäôöüßĽĹŔÄÔÖÜ".contains(c) {
        weight += 1;
    }
    if c.is_lowercase() {
        weight += 1;
    }
    if prev.is_alphabetic() {
        weight += if script(prev) == script(c) { 2 } else { -5 };
    }
    weight
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_in(table: &SingleByte, text: &str) -> Vec<u8> {
        text.chars().map(|c| table.byte(c).unwrap_or(b'?')).collect()
    }

    const CZECH: &str = "Příliš žluťoučký kůň úpěl ďábelské ódy. Šťastný Řehoř šel přes most.\n";
    const RUSSIAN: &str = "Съешь же ещё этих мягких французских булок, да выпей чаю. Привет мир!\n";

    #[test]
    fn czech_code_pages_are_told_apart() {
        for table in [&tables::WINDOWS_1250, &tables::ISO_8859_2, &tables::CP852] {
            let bytes = encode_in(table, CZECH);
            let found = detect(&bytes, true);
            assert_eq!(found.encoding.name(), table.name);
            assert!(!found.binary);
        }
    }

    #[test]
    fn cyrillic_code_pages_are_told_apart() {
        for table in [&tables::WINDOWS_1251, &tables::KOI8_R, &tables::CP866] {
            let bytes = encode_in(table, RUSSIAN);
            assert_eq!(detect(&bytes, true).encoding.name(), table.name);
        }
    }

    #[test]
    fn unicode_is_recognised() {
        assert_eq!(detect(CZECH.as_bytes(), true).encoding, Encoding::Utf8);
        assert_eq!(detect(b"plain ascii", true).encoding, Encoding::Utf8);
        // A sample cut in the middle of a character is still UTF-8.
        let cut = &CZECH.as_bytes()[..2];
        assert_eq!(detect(cut, false).encoding, Encoding::Utf8);
        let le: Vec<u8> = CZECH.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(detect(&le, true), Detection { encoding: Encoding::Utf16Le, bom: 0, binary: false });
        let mut be = vec![0xFE, 0xFF];
        be.extend(CZECH.encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(detect(&be, true), Detection { encoding: Encoding::Utf16Be, bom: 2, binary: false });
        assert_eq!(detect(b"\xEF\xBB\xBFabc", true).bom, 3);
    }

    #[test]
    fn binary_data_is_recognised() {
        assert!(detect(b"\x7fELF\x02\x01\x01\0\0\0\0", true).binary);
    }

    #[test]
    fn decoding_and_encoding_round_trip() {
        for encoding in ALL {
            for c in ['a', 'Ž', '\n'] {
                let Some(bytes) = encoding.encode(c) else { continue };
                assert_eq!(encoding.decode(&bytes), (c, bytes.len()), "{}", encoding.name());
                assert_eq!(encoding.back(&bytes), bytes.len());
            }
        }
        let emoji = Encoding::Utf16Le.encode('😀').unwrap_or_default();
        assert_eq!(Encoding::Utf16Le.decode(&emoji), ('😀', 4));
        assert_eq!(Encoding::Utf16Le.back(&emoji), 4);
        assert_eq!(Encoding::Utf8.decode(b"\xC5"), (char::REPLACEMENT_CHARACTER, 1));
        assert_eq!(Encoding::Utf8.decode(b"\xC5\xBEx"), ('ž', 2));
        assert_eq!(Encoding::Utf8.back("až".as_bytes()), 2);
        assert!(Encoding::Utf16Be.is_newline(&[0, b'\n']));
    }
}
