//! Reading a file in cached chunks, so that files of any size open at once
//! and a growing file can be followed.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

pub const CHUNK: usize = 64 * 1024;
/// Chunks kept in memory.
const CACHE: usize = 64;
/// Files that report size 0 (such as those in `/proc`) are read whole, up
/// to this much.
const SMALL_LIMIT: u64 = 16 * 1024 * 1024;

pub struct Source {
    file: Option<File>,
    len: u64,
    modified: Option<SystemTime>,
    /// Chunks by index, the most recently used last.
    chunks: Vec<(u64, Vec<u8>)>,
    /// A read error, kept for the status line.
    pub error: Option<String>,
}

impl Source {
    /// Opens a regular file.
    ///
    /// # Errors
    /// When the file cannot be opened or is not a regular file.
    pub fn open(path: &Path) -> io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                nearmc_core::t!("není to obyčejný soubor", "not a regular file"),
            ));
        }
        let mut file = File::open(path)?;
        if meta.len() == 0 {
            let mut data = Vec::new();
            (&mut file).take(SMALL_LIMIT).read_to_end(&mut data)?;
            if !data.is_empty() {
                return Ok(Self::memory(&data));
            }
        }
        Ok(Self { len: meta.len(), modified: meta.modified().ok(), file: Some(file), chunks: Vec::new(), error: None })
    }

    /// A source over bytes in memory.
    #[must_use]
    pub fn memory(data: &[u8]) -> Self {
        let len = data.len() as u64;
        let chunks = data.chunks(CHUNK).enumerate().map(|(i, c)| (i as u64, c.to_vec())).collect();
        Self { file: None, len, modified: None, chunks, error: None }
    }

    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Looks at the file again; returns whether it changed (then the cache
    /// is dropped).
    pub fn refresh(&mut self) -> bool {
        let Some(file) = &self.file else { return false };
        let Ok(meta) = file.metadata() else { return false };
        let modified = meta.modified().ok();
        if meta.len() == self.len && modified == self.modified {
            return false;
        }
        self.len = meta.len();
        self.modified = modified;
        self.chunks.clear();
        true
    }

    /// The chunk with index `index` (shorter at the end of the file).
    fn chunk(&mut self, index: u64) -> &[u8] {
        if let Some(i) = self.chunks.iter().rposition(|(n, _)| *n == index) {
            let last = self.chunks.len() - 1;
            if i != last {
                let chunk = self.chunks.remove(i);
                self.chunks.push(chunk);
            }
        } else {
            let data = self.load(index);
            if self.file.is_some() && self.chunks.len() >= CACHE {
                self.chunks.remove(0);
            }
            self.chunks.push((index, data));
        }
        self.chunks.last().map_or(&[], |(_, data)| data.as_slice())
    }

    fn load(&mut self, index: u64) -> Vec<u8> {
        let Some(file) = &mut self.file else { return Vec::new() };
        let start = index * CHUNK as u64;
        if start >= self.len {
            return Vec::new();
        }
        let want = usize::try_from((self.len - start).min(CHUNK as u64)).unwrap_or(CHUNK);
        let mut data = vec![0; want];
        let result = file.seek(SeekFrom::Start(start)).and_then(|_| {
            let mut filled = 0;
            while filled < want {
                match file.read(&mut data[filled..]) {
                    Ok(0) => break,
                    Ok(n) => filled += n,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                    Err(err) => return Err(err),
                }
            }
            Ok(filled)
        });
        match result {
            Ok(filled) => data.truncate(filled),
            Err(err) => {
                self.error = Some(err.to_string());
                data.clear();
            }
        }
        data
    }

    /// Bytes from `pos` to the end of its chunk (empty at the end of the
    /// file).
    pub fn tail_of_chunk(&mut self, pos: u64) -> &[u8] {
        if pos >= self.len {
            return &[];
        }
        let offset = usize::try_from(pos % CHUNK as u64).unwrap_or(0);
        self.chunk(pos / CHUNK as u64).get(offset..).unwrap_or(&[])
    }

    /// Up to `len` bytes from `pos`.
    pub fn read(&mut self, pos: u64, len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len.min(usize::try_from(self.len.saturating_sub(pos)).unwrap_or(len)));
        let mut at = pos;
        while out.len() < len && at < self.len {
            let piece = self.tail_of_chunk(at);
            if piece.is_empty() {
                break;
            }
            let take = piece.len().min(len - out.len());
            out.extend_from_slice(&piece[..take]);
            at += take as u64;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_across_chunks() {
        let data: Vec<u8> = (0..3 * CHUNK + 10).map(|i| u8::try_from(i % 251).unwrap()).collect();
        let mut source = Source::memory(&data);
        assert_eq!(source.len(), data.len() as u64);
        let pos = CHUNK - 3;
        assert_eq!(source.read(pos as u64, 10), data[pos..pos + 10]);
        assert_eq!(source.read(data.len() as u64 - 2, 10), data[data.len() - 2..]);
        assert_eq!(source.read(data.len() as u64, 10), b"");
    }

    #[test]
    fn a_growing_file_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        std::fs::write(&path, b"first\n").unwrap();
        let mut source = Source::open(&path).unwrap();
        assert_eq!(source.read(0, 100), b"first\n");
        assert!(!source.refresh());
        std::fs::write(&path, b"first\nsecond\n").unwrap();
        assert!(source.refresh());
        assert_eq!(source.read(0, 100), b"first\nsecond\n");
    }

    #[test]
    fn directories_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Source::open(dir.path()).is_err());
    }
}
