//! The edited text and its file: encoding, byte order mark, line endings,
//! loading and saving.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nearmc_viewer::encoding::{self, Encoding};
use ropey::Rope;

/// How lines end in the file. Inside the editor every line ends with LF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
    Cr,
}

impl Eol {
    /// The line ending of a new file on this system.
    #[must_use]
    pub const fn native() -> Self {
        if cfg!(windows) { Self::CrLf } else { Self::Lf }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }

    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// A file loaded for editing.
pub struct Loaded {
    pub text: String,
    pub encoding: Encoding,
    pub bom: bool,
    pub eol: Eol,
    /// The file mixed line endings; saving unifies them to `eol`.
    pub mixed_eol: bool,
    /// Decoding could not keep every byte (broken sequences); saving
    /// would change them.
    pub lossy: bool,
}

/// Reads `path`; a missing file is a new, empty one.
///
/// # Errors
/// When the file exists but cannot be read.
pub fn load(path: &Path) -> io::Result<Option<Loaded>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let detection = encoding::detect(&bytes, true);
    Ok(Some(decode(&bytes, detection.encoding, detection.bom > 0)))
}

/// Decodes `bytes` (with a byte order mark when `bom`) as `encoding`.
#[must_use]
pub fn decode(bytes: &[u8], encoding: Encoding, bom: bool) -> Loaded {
    let bom_len = if bom { bom_bytes(encoding).len() } else { 0 };
    let body = bytes.get(bom_len..).unwrap_or_default();
    let raw = encoding.decode_all(body);
    let lossy = encode_raw(&raw, encoding).is_none_or(|back| back != body);
    let (text, eol, mixed_eol) = normalize(&raw);
    Loaded { text, encoding, bom: bom_len > 0, eol, mixed_eol, lossy }
}

/// Converts every line ending to LF; returns the text, the most common
/// ending and whether there were others.
fn normalize(raw: &str) -> (String, Eol, bool) {
    let (mut lf, mut crlf, mut cr) = (0usize, 0usize, 0usize);
    let mut text = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {
                chars.next();
                crlf += 1;
                text.push('\n');
            }
            '\r' => {
                cr += 1;
                text.push('\n');
            }
            '\n' => {
                lf += 1;
                text.push('\n');
            }
            c => text.push(c),
        }
    }
    let eol = if lf + crlf + cr == 0 {
        Eol::native()
    } else if crlf >= lf && crlf >= cr {
        Eol::CrLf
    } else if lf >= cr {
        Eol::Lf
    } else {
        Eol::Cr
    };
    let kinds = [lf, crlf, cr].iter().filter(|&&n| n > 0).count();
    (text, eol, kinds > 1)
}

const fn bom_bytes(encoding: Encoding) -> &'static [u8] {
    match encoding {
        Encoding::Utf8 => &[0xEF, 0xBB, 0xBF],
        Encoding::Utf16Le => &[0xFF, 0xFE],
        Encoding::Utf16Be => &[0xFE, 0xFF],
        Encoding::Single(_) => &[],
    }
}

/// Whether `encoding` can start with a byte order mark.
#[must_use]
pub const fn has_bom(encoding: Encoding) -> bool {
    !bom_bytes(encoding).is_empty()
}

fn encode_raw(text: &str, encoding: Encoding) -> Option<Vec<u8>> {
    if encoding == Encoding::Utf8 {
        return Some(text.as_bytes().to_vec());
    }
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        out.extend(encoding.encode(c)?);
    }
    Some(out)
}

/// How the text is written to disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub encoding: Encoding,
    pub bom: bool,
    pub eol: Eol,
}

/// The bytes of `rope` in `format`, and how many characters the encoding
/// could not express (written as `?`).
#[must_use]
pub fn encode(rope: &Rope, format: Format) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(rope.len_bytes() + 16);
    if format.bom {
        out.extend_from_slice(bom_bytes(format.encoding));
    }
    let mut missing = 0;
    let question = format.encoding.encode('?').unwrap_or_else(|| vec![b'?']);
    let eol: Vec<u8> = format.eol.text().chars().filter_map(|c| format.encoding.encode(c)).flatten().collect();
    for chunk in rope.chunks() {
        if format.encoding == Encoding::Utf8 && format.eol == Eol::Lf {
            out.extend_from_slice(chunk.as_bytes());
            continue;
        }
        for c in chunk.chars() {
            if c == '\n' {
                out.extend_from_slice(&eol);
            } else if let Some(bytes) = format.encoding.encode(c) {
                out.extend(bytes);
            } else {
                missing += 1;
                out.extend_from_slice(&question);
            }
        }
    }
    (out, missing)
}

/// The modification time of `path`, if it exists.
#[must_use]
pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Writes `bytes` to `path` so that a failure midway leaves the old file
/// whole: into a new file beside it that then replaces the original, with
/// its permissions. Files with several hard links are written in place, so
/// that every link sees the change.
///
/// # Errors
/// When the file cannot be written.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let meta = fs::metadata(path).ok();
    if meta.as_ref().is_some_and(|m| hard_links(m) > 1) {
        return fs::write(path, bytes);
    }
    let Some(temp) = temp_beside(path) else { return fs::write(path, bytes) };
    let result = (|| {
        let mut file = fs::File::options().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Some(meta) = &meta {
            fs::set_permissions(&temp, meta.permissions())?;
        }
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        // A folder we may not create files in, but the file is writable.
        if meta.is_some() {
            return fs::write(path, bytes);
        }
    }
    result
}

#[cfg(unix)]
fn hard_links(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    meta.nlink()
}

#[cfg(not(unix))]
const fn hard_links(_meta: &fs::Metadata) -> u64 {
    1
}

fn temp_beside(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    let dir = path.parent()?;
    (0..100).map(|i| dir.join(format!(".{name}.nearmc-{}-{i}", std::process::id()))).find(|p| !p.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_are_detected_and_converted() {
        let loaded = decode(b"a\r\nb\r\nc", Encoding::Utf8, false);
        assert_eq!(loaded.text, "a\nb\nc");
        assert_eq!(loaded.eol, Eol::CrLf);
        assert!(!loaded.mixed_eol);
        let mixed = decode(b"a\nb\nc\r\n", Encoding::Utf8, false);
        assert_eq!(mixed.eol, Eol::Lf);
        assert!(mixed.mixed_eol);
        assert_eq!(decode(b"a\rb", Encoding::Utf8, false).eol, Eol::Cr);
    }

    #[test]
    fn round_trip_keeps_bytes() {
        let bytes = "žluťoučký\r\nkůň\r\n".as_bytes();
        let loaded = decode(bytes, Encoding::Utf8, false);
        let format = Format { encoding: Encoding::Utf8, bom: false, eol: loaded.eol };
        assert_eq!(encode(&Rope::from_str(&loaded.text), format).0, bytes);
        // Windows-1250 with a BOM-less file.
        let table = nearmc_viewer::encoding::ALL[3];
        let cp: Vec<u8> = "kůň\n".chars().flat_map(|c| table.encode(c).unwrap_or_default()).collect();
        let loaded = decode(&cp, table, false);
        assert_eq!(loaded.text, "kůň\n");
        assert!(!loaded.lossy);
        assert_eq!(encode(&Rope::from_str(&loaded.text), Format { encoding: table, bom: false, eol: Eol::Lf }).0, cp);
    }

    #[test]
    fn broken_utf8_is_lossy() {
        assert!(decode(b"ok \xff\xfe", Encoding::Utf8, false).lossy);
        assert!(!decode(b"ok", Encoding::Utf8, false).lossy);
    }

    #[test]
    fn utf16_with_bom() {
        let bytes = [0xFF, 0xFE, b'a', 0, b'\r', 0, b'\n', 0];
        let loaded = decode(&bytes, Encoding::Utf16Le, true);
        assert_eq!(loaded.text, "a\n");
        assert!(loaded.bom);
        let format = Format { encoding: Encoding::Utf16Le, bom: true, eol: Eol::CrLf };
        assert_eq!(encode(&Rope::from_str(&loaded.text), format).0, bytes);
    }

    #[test]
    fn missing_characters_are_counted() {
        let table = nearmc_viewer::encoding::ALL[3];
        let (bytes, missing) = encode(&Rope::from_str("a€b😀"), Format { encoding: table, bom: false, eol: Eol::Lf });
        assert_eq!(missing, 1);
        assert_eq!(bytes.len(), 4);
    }

    #[test]
    fn writing_replaces_the_file() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("soubor.txt");
        write(&path, b"one").unwrap_or_else(|e| panic!("{e}"));
        write(&path, b"two").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fs::read(&path).unwrap_or_default(), b"two");
        assert_eq!(fs::read_dir(dir.path()).map_or(0, Iterator::count), 1, "no temporary file left");
    }
}
