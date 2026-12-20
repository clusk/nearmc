//! Archives as directories: zip and tar, plain or compressed with gzip,
//! xz, zstd or bzip2. Read, unpack, and make or add to ([`pack`]).
//!
//! A path such as `/home/u/fotky.zip/2026/leden` names the directory
//! `2026/leden` inside the archive `/home/u/fotky.zip`: [`split`] finds the
//! archive in it. The list of members is read once and kept (until the
//! archive changes); nothing is unpacked to show a directory. Member names
//! that would leave the archive (`..`, absolute paths) are left out.

mod pack;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use nearmc_core::{Entry, EntryKind, t, tf};

use crate::ops::{
    Answer, Cancelled, Conflict, Control, Ctx, Existing, Report, Resolution, Stop, Ui, describe, step, unique_name,
};

pub use pack::pack;

/// How the members are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    Tar(Compression),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    None,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
}

/// File name endings of archives, longest first where they overlap.
const SUFFIXES: &[(&str, Option<Format>)] = &[
    (".tar.gz", Some(Format::Tar(Compression::Gzip))),
    (".tgz", Some(Format::Tar(Compression::Gzip))),
    (".tar.xz", Some(Format::Tar(Compression::Xz))),
    (".txz", Some(Format::Tar(Compression::Xz))),
    (".tar.zst", Some(Format::Tar(Compression::Zstd))),
    (".tzst", Some(Format::Tar(Compression::Zstd))),
    (".tar.bz2", Some(Format::Tar(Compression::Bzip2))),
    (".tbz2", Some(Format::Tar(Compression::Bzip2))),
    (".tbz", Some(Format::Tar(Compression::Bzip2))),
    (".tar", Some(Format::Tar(Compression::None))),
    (".zip", Some(Format::Zip)),
    (".jar", Some(Format::Zip)),
    (".war", Some(Format::Zip)),
    (".apk", Some(Format::Zip)),
];

/// The archive ending of a file name as it is listed (`.tar.gz`).
#[must_use]
pub fn suffix_of(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    SUFFIXES.iter().find(|(suffix, _)| name.len() > suffix.len() && name.ends_with(suffix)).map(|(suffix, _)| *suffix)
}

/// The archive format a file name stands for.
#[must_use]
pub fn format_of(name: &str) -> Option<Format> {
    let name = name.to_lowercase();
    SUFFIXES.iter().find(|(suffix, _)| name.len() > suffix.len() && name.ends_with(suffix)).and_then(|(_, f)| *f)
}

/// The archive in `path` and the directory inside it, or `None` for a
/// path on the disk itself.
#[must_use]
pub fn split(path: &Path) -> Option<(PathBuf, PathBuf)> {
    for ancestor in path.ancestors() {
        let Ok(meta) = fs::metadata(ancestor) else { continue };
        if meta.is_dir() {
            return None;
        }
        let name = ancestor.file_name()?.to_string_lossy();
        if meta.is_file() && format_of(&name).is_some() {
            let inner = path.strip_prefix(ancestor).ok()?.to_path_buf();
            return Some((ancestor.to_path_buf(), inner));
        }
        return None;
    }
    None
}

/// One member of an archive.
#[derive(Clone, Debug)]
struct Member {
    /// Relative path inside the archive, only normal components.
    path: PathBuf,
    kind: Kind,
    size: u64,
    modified: Option<SystemTime>,
    mode: u32,
    /// Where a symbolic or hard link points.
    link: Option<PathBuf>,
    /// The position in a zip archive; `None` for directories only implied
    /// by the paths of their contents.
    index: Option<usize>,
    encrypted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Dir,
    File,
    Symlink,
    HardLink,
}

/// The members of an archive and who is in which directory.
#[derive(Debug)]
pub struct Index {
    format: Format,
    members: Vec<Member>,
    children: HashMap<PathBuf, Vec<usize>>,
}

impl Index {
    fn new(format: Format, members: Vec<Member>) -> Self {
        let mut index = Self { format, members: Vec::new(), children: HashMap::new() };
        let mut at: HashMap<PathBuf, usize> = HashMap::new();
        index.children.insert(PathBuf::new(), Vec::new());
        for member in members {
            // Directories implied by the path come first.
            for ancestor in member.path.ancestors().skip(1).collect::<Vec<_>>().into_iter().rev().skip(1) {
                if !at.contains_key(ancestor) {
                    let dir = Member {
                        path: ancestor.to_path_buf(),
                        kind: Kind::Dir,
                        size: 0,
                        modified: None,
                        mode: 0,
                        link: None,
                        index: None,
                        encrypted: false,
                    };
                    index.add(&mut at, dir);
                }
            }
            match at.get(&member.path) {
                // A later entry of the same name wins (tar appends); an
                // explicit directory replaces an implied one.
                Some(&i) => index.members[i] = member,
                None => index.add(&mut at, member),
            }
        }
        // Implied directories get the time of the newest thing in them.
        let mut times: HashMap<PathBuf, SystemTime> = HashMap::new();
        for member in &index.members {
            if let Some(time) = member.modified {
                for ancestor in member.path.ancestors().skip(1) {
                    let newest = times.entry(ancestor.to_path_buf()).or_insert(time);
                    *newest = (*newest).max(time);
                }
            }
        }
        for member in &mut index.members {
            if member.index.is_none() {
                member.modified = times.get(&member.path).copied();
            }
        }
        index
    }

    fn add(&mut self, at: &mut HashMap<PathBuf, usize>, member: Member) {
        let i = self.members.len();
        let parent = member.path.parent().map_or_default(Path::to_path_buf);
        self.children.entry(parent).or_default().push(i);
        if member.kind == Kind::Dir {
            self.children.entry(member.path.clone()).or_default();
        }
        at.insert(member.path.clone(), i);
        self.members.push(member);
    }

    /// `path` with symbolic links to directories inside the archive followed.
    fn resolve(&self, path: &Path) -> Option<PathBuf> {
        let mut resolved = PathBuf::new();
        let mut hops = 0;
        for part in path.components() {
            resolved.push(part);
            if self.children.contains_key(&resolved) {
                continue;
            }
            let member = self.members.iter().find(|m| m.path == resolved && m.kind == Kind::Symlink)?;
            hops += 1;
            if hops > 8 {
                return None;
            }
            resolved = link_target(&member.path, member.link.as_deref()?)?;
            if !self.children.contains_key(&resolved) {
                resolved = self.resolve(&resolved)?;
            }
        }
        Some(resolved)
    }

    /// The listing of directory `inner`.
    ///
    /// # Errors
    /// When there is no such directory in the archive.
    pub fn list(&self, inner: &Path) -> io::Result<Vec<Entry>> {
        let dir = self
            .resolve(inner)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, t!("v archivu není", "not in the archive")))?;
        let children = self.children.get(&dir).ok_or_else(|| io::Error::from(io::ErrorKind::NotADirectory))?;
        Ok(children.iter().map(|&i| self.entry(&self.members[i])).collect())
    }

    fn entry(&self, member: &Member) -> Entry {
        let name = member.path.file_name().map_or_default(OsString::from);
        let kind = match member.kind {
            Kind::Dir => EntryKind::Dir,
            Kind::File | Kind::HardLink => EntryKind::File,
            Kind::Symlink => {
                let target = member.link.as_deref().and_then(|link| link_target(&member.path, link));
                let to_dir =
                    target.as_deref().is_some_and(|t| self.resolve(t).is_some_and(|t| self.children.contains_key(&t)));
                let exists = to_dir || target.is_some_and(|t| self.members.iter().any(|m| m.path == t));
                EntryKind::Symlink { to_dir, broken: !exists }
            }
        };
        let mut entry = Entry::new(name, kind);
        entry.size = member.size;
        entry.modified = member.modified;
        entry.mode = member.mode;
        entry.link_target.clone_from(&member.link);
        entry
    }

    /// The members at or below `selected` (paths inside), in archive order.
    fn chosen(&self, selected: &[PathBuf]) -> Vec<usize> {
        let mut chosen: Vec<usize> =
            (0..self.members.len()).filter(|&i| selected.iter().any(|s| self.members[i].path.starts_with(s))).collect();
        // Archive order: tar can only be read front to back.
        chosen.sort_by_key(|&i| self.members[i].index.unwrap_or(0));
        chosen
    }
}

/// Where a link at `at` pointing to `link` leads, inside the archive.
fn link_target(at: &Path, link: &Path) -> Option<PathBuf> {
    let base = if link.is_absolute() { PathBuf::new() } else { at.parent()?.to_path_buf() };
    let mut out = base;
    for part in link.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    Some(out)
}

/// Only the normal components of a member name; `None` when it would
/// climb out of the archive or is empty.
fn clean(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
            Component::ParentDir => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

// ---- reading -----------------------------------------------------------------

fn bad(err: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, tf!("poškozený archiv: {err}", "corrupt archive: {err}"))
}

fn open_zip(path: &Path) -> io::Result<zip::ZipArchive<BufReader<File>>> {
    zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(bad)
}

fn open_tar(path: &Path, compression: Compression) -> io::Result<tar::Archive<Box<dyn Read>>> {
    let file = BufReader::new(File::open(path)?);
    let reader: Box<dyn Read> = match compression {
        Compression::None => Box::new(file),
        Compression::Gzip => Box::new(flate2::bufread::MultiGzDecoder::new(file)),
        Compression::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
        Compression::Zstd => Box::new(ruzstd::decoding::StreamingDecoder::new(file).map_err(bad)?),
        Compression::Bzip2 => Box::new(bzip2::bufread::MultiBzDecoder::new(file)),
    };
    Ok(tar::Archive::new(reader))
}

/// A zip time (local, two-second steps) as a system time.
fn zip_time(time: zip::DateTime) -> Option<SystemTime> {
    use chrono::{Local, NaiveDate, TimeZone};
    let date = NaiveDate::from_ymd_opt(time.year().into(), time.month().into(), time.day().into())?;
    let naive = date.and_hms_opt(time.hour().into(), time.minute().into(), time.second().into())?;
    let local = Local.from_local_datetime(&naive).earliest()?;
    Some(SystemTime::from(local))
}

fn read_zip(path: &Path) -> io::Result<Vec<Member>> {
    let mut zip = open_zip(path)?;
    let mut members = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let mut file = zip.by_index_raw(i).map_err(bad)?;
        let Some(name) = file.enclosed_name().as_deref().and_then(clean) else { continue };
        let symlink = file.is_symlink();
        let mut link = None;
        if symlink && file.size() < 4096 {
            let mut target = String::new();
            // Stored links are plain text; compressed ones stay unknown.
            if file.compression() == zip::CompressionMethod::Stored && file.read_to_string(&mut target).is_ok() {
                link = Some(PathBuf::from(target));
            }
        }
        let kind = if file.is_dir() {
            Kind::Dir
        } else if symlink {
            Kind::Symlink
        } else {
            Kind::File
        };
        members.push(Member {
            path: name,
            kind,
            size: if kind == Kind::Dir { 0 } else { file.size() },
            modified: file.last_modified().and_then(zip_time),
            mode: file.unix_mode().unwrap_or(0),
            link,
            index: Some(i),
            encrypted: file.encrypted(),
        });
    }
    Ok(members)
}

fn read_tar(path: &Path, compression: Compression) -> io::Result<Vec<Member>> {
    let mut archive = open_tar(path, compression)?;
    let mut members = Vec::new();
    for (i, entry) in archive.entries().map_err(bad)?.enumerate() {
        let entry = entry.map_err(bad)?;
        let header = entry.header();
        let kind = match header.entry_type() {
            tar::EntryType::Directory => Kind::Dir,
            tar::EntryType::Symlink => Kind::Symlink,
            tar::EntryType::Link => Kind::HardLink,
            tar::EntryType::Regular | tar::EntryType::Continuous | tar::EntryType::GNUSparse => Kind::File,
            // Devices, FIFOs and the like cannot be unpacked by a user.
            _ => continue,
        };
        let Some(name) = entry.path().ok().as_deref().and_then(clean) else { continue };
        let link = entry.link_name().ok().flatten().map(std::borrow::Cow::into_owned);
        members.push(Member {
            path: name,
            kind,
            size: if kind == Kind::File { entry.size() } else { 0 },
            modified: header.mtime().ok().map(|s| SystemTime::UNIX_EPOCH + Duration::from_secs(s)),
            mode: header.mode().unwrap_or(0),
            link,
            index: Some(i),
            encrypted: false,
        });
    }
    Ok(members)
}

/// Read archives, while their size and time stay the same.
type Cache = Mutex<Vec<(PathBuf, u64, Option<SystemTime>, Arc<Index>)>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Cache::default)
}

/// The index of `archive`, read now or kept from before.
///
/// # Errors
/// When the archive cannot be read or is broken.
pub fn index(archive: &Path) -> io::Result<Arc<Index>> {
    let meta = fs::metadata(archive)?;
    let (len, modified) = (meta.len(), meta.modified().ok());
    {
        let kept = cache().lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((.., index)) = kept.iter().find(|(p, l, m, _)| p == archive && *l == len && *m == modified) {
            return Ok(Arc::clone(index));
        }
    }
    let name = archive.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
    let format = format_of(&name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, t!("není to archiv", "not an archive")))?;
    let members = match format {
        Format::Zip => read_zip(archive)?,
        Format::Tar(compression) => read_tar(archive, compression)?,
    };
    let index = Arc::new(Index::new(format, members));
    let mut kept = cache().lock().unwrap_or_else(PoisonError::into_inner);
    kept.retain(|(p, ..)| p != archive);
    kept.push((archive.to_path_buf(), len, modified, Arc::clone(&index)));
    if kept.len() > 4 {
        kept.remove(0);
    }
    Ok(index)
}

/// The listing of directory `inner` of `archive`.
///
/// # Errors
/// When the archive cannot be read or has no such directory.
pub fn read_dir(archive: &Path, inner: &Path) -> io::Result<Vec<Entry>> {
    index(archive)?.list(inner)
}

// ---- extracting -------------------------------------------------------------

/// Unpacks `sources` (paths inside one archive directory, as [`split`]
/// reads them) into the directory `target`, keeping their structure
/// below that directory. Existing files are handled as `existing` says.
pub fn extract(sources: &[PathBuf], target: &Path, existing: Existing, control: &Control, ui: &mut dyn Ui) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let Some((archive, first)) = sources.first().and_then(|s| split(s)) else {
        if let Some(source) = sources.first() {
            ctx.fail(source, t!("není v archivu", "not in the archive"));
        }
        return ctx.into_report(0);
    };
    let base = first.parent().map_or_default(Path::to_path_buf);
    let selected: Vec<PathBuf> =
        sources.iter().filter_map(|s| s.strip_prefix(&archive).ok()).map(Path::to_path_buf).collect();
    let Ok(index) =
        ctx.attempt(&archive, t!("Nelze přečíst archiv", "Cannot read the archive"), |_| index(&archive))
    else {
        return ctx.into_report(0);
    };
    if ctx
        .attempt(target, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| fs::create_dir_all(target))
        .is_err()
    {
        return ctx.into_report(0);
    }
    let chosen = index.chosen(&selected);
    ctx.progress.total_items = chosen.len() as u64;
    ctx.progress.total_bytes = chosen.iter().map(|&i| index.members[i].size).sum();
    let mut unpack = Unpack { ctx, archive: &archive, target, base: &base, existing, done: HashMap::new() };
    let result = match index.format {
        Format::Zip => unpack.zip(&index, &chosen),
        Format::Tar(compression) => unpack.tar(&index, &chosen, compression),
    };
    if result.is_err() {
        unpack.ctx.cancel();
    }
    let done = selected.iter().filter(|s| unpack.done.keys().any(|d| d.starts_with(s))).count();
    unpack.ctx.into_report(done)
}

struct Unpack<'a, 'c> {
    ctx: Ctx<'c>,
    archive: &'a Path,
    target: &'a Path,
    /// The archive directory the sources are in.
    base: &'a Path,
    existing: Existing,
    /// Unpacked members and where they went (for hard links).
    done: HashMap<PathBuf, PathBuf>,
}

impl Unpack<'_, '_> {
    fn zip(&mut self, index: &Index, chosen: &[usize]) -> Result<(), Cancelled> {
        let mut zip =
            match self.ctx.attempt(self.archive, t!("Nelze otevřít archiv", "Cannot open the archive"), |_| {
                open_zip(self.archive)
            }) {
                Ok(zip) => zip,
                Err(Stop::Cancel) => return Err(Cancelled),
                Err(_) => return Ok(()),
            };
        for &i in chosen {
            let member = &index.members[i];
            if !self.ctx.proceed() {
                return Err(Cancelled);
            }
            let source = self.archive.join(&member.path);
            if member.encrypted {
                self.ctx.fail(&source, t!("soubor je zašifrovaný", "the file is encrypted"));
                continue;
            }
            match (member.kind, member.index) {
                (Kind::File | Kind::Symlink | Kind::HardLink, Some(at)) => {
                    let file = zip.by_index(at).map_err(bad);
                    match file {
                        Ok(mut file) => {
                            self.member(member, &mut file)?;
                        }
                        Err(err) => self.ctx.fail(&source, describe(&err)),
                    }
                }
                _ => {
                    self.member(member, &mut io::empty())?;
                }
            }
        }
        Ok(())
    }

    fn tar(&mut self, index: &Index, chosen: &[usize], compression: Compression) -> Result<(), Cancelled> {
        // Implied directories have no entry of their own: make them first.
        let mut wanted: HashMap<usize, usize> = HashMap::new();
        for &i in chosen {
            match index.members[i].index {
                Some(at) => {
                    wanted.insert(at, i);
                }
                None => {
                    self.member(&index.members[i], &mut io::empty())?;
                }
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let mut archive =
            match self.ctx.attempt(self.archive, t!("Nelze otevřít archiv", "Cannot open the archive"), |_| {
                open_tar(self.archive, compression)
            }) {
                Ok(archive) => archive,
                Err(Stop::Cancel) => return Err(Cancelled),
                Err(_) => return Ok(()),
            };
        let entries = match archive.entries() {
            Ok(entries) => entries,
            Err(err) => {
                self.ctx.fail(self.archive, describe(&err));
                return Ok(());
            }
        };
        for (at, entry) in entries.enumerate() {
            if !self.ctx.proceed() {
                return Err(Cancelled);
            }
            let mut entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    self.ctx.fail(self.archive, tf!("poškozený archiv: {}", "corrupt archive: {}", describe(&err)));
                    return Ok(());
                }
            };
            if let Some(&i) = wanted.get(&at) {
                // A later member of the same name replaced this one.
                let member = &index.members[i];
                if member.index == Some(at) {
                    self.member(member, &mut entry)?;
                }
                wanted.remove(&at);
                if wanted.is_empty() {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Unpacks one member whose data `data` reads.
    fn member(&mut self, member: &Member, data: &mut dyn Read) -> Result<bool, Cancelled> {
        let source = self.archive.join(&member.path);
        let Ok(relative) = member.path.strip_prefix(self.base) else { return Ok(false) };
        let mut dest = self.target.join(relative);
        self.ctx.begin(&source, Some(&dest), member.size);
        if !self.safe(&dest) {
            self.ctx.fail(&source, t!("cesta vede přes odkaz", "the path goes through a link"));
            self.ctx.finish();
            return Ok(false);
        }
        let written = match member.kind {
            Kind::Dir => {
                step!(
                    self.ctx
                        .attempt(&dest, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| make_dir(&dest))
                );
                true
            }
            Kind::File => self.file(member, &source, &mut dest, data)?,
            Kind::Symlink => self.symlink(member, &source, &mut dest, data)?,
            Kind::HardLink => self.hard_link(member, &source, &mut dest)?,
        };
        if written {
            self.done.insert(member.path.clone(), dest);
        }
        self.ctx.finish();
        Ok(written)
    }

    /// No directory between the target and `dest` is a symbolic link (one
    /// unpacked a moment ago could lead anywhere).
    fn safe(&self, dest: &Path) -> bool {
        let Ok(relative) = dest.strip_prefix(self.target) else { return false };
        let mut at = self.target.to_path_buf();
        let parts: Vec<_> = relative.components().collect();
        for part in parts.iter().take(parts.len().saturating_sub(1)) {
            at.push(part);
            if fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
                return false;
            }
        }
        true
    }

    fn file(
        &mut self,
        member: &Member,
        source: &Path,
        dest: &mut PathBuf,
        data: &mut dyn Read,
    ) -> Result<bool, Cancelled> {
        if let Some(parent) = dest.parent() {
            step!(self.ctx.attempt(parent, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| {
                fs::create_dir_all(parent)
            }));
        }
        let Some(replace) = self.resolve(member, source, dest)? else { return Ok(false) };
        // A new file directly; a replaced one only once complete.
        let temp = if replace { unique_name(&dest.with_extension("nearmc-part")) } else { dest.clone() };
        let file = File::options().write(true).create_new(true).open(&temp);
        let mut file = match file {
            Ok(file) => file,
            Err(err) => {
                self.ctx
                    .fail(source, tf!("Nelze zapsat {}: {}", "Cannot write {}: {}", dest.display(), describe(&err)));
                return Ok(false);
            }
        };
        let copied = self.copy(data, &mut file);
        let finished = copied.and_then(|()| {
            if let Some(time) = member.modified {
                let _ = file.set_modified(time);
            }
            drop(file);
            set_mode(&temp, member.mode);
            if replace { fs::rename(&temp, &*dest) } else { Ok(()) }
        });
        match finished {
            Ok(()) => Ok(true),
            Err(err) => {
                let _ = fs::remove_file(&temp);
                if self.ctx.control().is_cancelled() {
                    return Err(Cancelled);
                }
                self.ctx.fail(source, describe(&err));
                Ok(false)
            }
        }
    }

    fn copy(&mut self, data: &mut dyn Read, out: &mut File) -> io::Result<()> {
        let mut buf = vec![0; 256 * 1024];
        loop {
            if !self.ctx.proceed() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, t!("přerušeno", "interrupted")));
            }
            let n = match data.read(&mut buf) {
                Ok(0) => return out.flush(),
                Ok(n) => n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(bad(describe(&err))),
            };
            out.write_all(&buf[..n])?;
            self.ctx.add_bytes(n as u64);
        }
    }

    fn symlink(
        &mut self,
        member: &Member,
        source: &Path,
        dest: &mut PathBuf,
        data: &mut dyn Read,
    ) -> Result<bool, Cancelled> {
        let link = if let Some(link) = &member.link {
            link.clone()
        } else {
            // A zip link keeps its target as the data.
            let mut text = String::new();
            if data.read_to_string(&mut text).is_err() || text.is_empty() {
                self.ctx.fail(source, t!("odkaz bez cíle", "link without a target"));
                return Ok(false);
            }
            PathBuf::from(text)
        };
        if fs::symlink_metadata(&*dest).is_ok() {
            if self.resolve(member, source, dest)?.is_none() {
                return Ok(false);
            }
            let _ = fs::remove_file(&*dest);
        }
        if let Some(parent) = dest.parent() {
            step!(self.ctx.attempt(parent, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| {
                fs::create_dir_all(parent)
            }));
        }
        match make_symlink(&link, dest) {
            Ok(()) => Ok(true),
            Err(err) => {
                self.ctx.fail(source, tf!("Nelze vytvořit odkaz: {}", "Cannot create link: {}", describe(&err)));
                Ok(false)
            }
        }
    }

    fn hard_link(&mut self, member: &Member, source: &Path, dest: &mut PathBuf) -> Result<bool, Cancelled> {
        let original = member.link.as_deref().and_then(clean).and_then(|l| self.done.get(&l).cloned());
        let Some(original) = original else {
            self.ctx.fail(
                source,
                t!("pevný odkaz na soubor, který se nerozbaloval", "hard link to a file that was not extracted"),
            );
            return Ok(false);
        };
        if fs::symlink_metadata(&*dest).is_ok() {
            if self.resolve(member, source, dest)?.is_none() {
                return Ok(false);
            }
            let _ = fs::remove_file(&*dest);
        }
        match fs::hard_link(&original, &*dest).or_else(|_| fs::copy(&original, &*dest).map(drop)) {
            Ok(()) => Ok(true),
            Err(err) => {
                self.ctx.fail(source, describe(&err));
                Ok(false)
            }
        }
    }

    /// What to do when `dest` exists: `Some(true)` replace, `Some(false)`
    /// write it new (maybe under another name), `None` leave it.
    fn resolve(&mut self, member: &Member, source: &Path, dest: &mut PathBuf) -> Result<Option<bool>, Cancelled> {
        loop {
            let Ok(meta) = fs::symlink_metadata(&*dest) else { return Ok(Some(false)) };
            if meta.is_dir() {
                self.ctx.fail(
                    dest,
                    t!("v cíli je adresář stejného jména", "a folder with the same name exists in the target"),
                );
                return Ok(None);
            }
            let resolution = match self.existing {
                Existing::Ask => {
                    let conflict = Conflict {
                        source: source.to_path_buf(),
                        target: dest.clone(),
                        source_size: member.size,
                        source_modified: member.modified,
                        target_size: meta.len(),
                        target_modified: meta.modified().ok(),
                        can_append: false,
                    };
                    let Answer { resolution, for_all } = self.ctx.conflict(&conflict);
                    if for_all {
                        self.existing = match resolution {
                            Resolution::Overwrite | Resolution::Append => Existing::Overwrite,
                            Resolution::Skip => Existing::Skip,
                            Resolution::OverwriteOlder => Existing::OverwriteOlder,
                            Resolution::Rename(_) => Existing::Rename,
                            Resolution::Cancel => Existing::Ask,
                        };
                    }
                    resolution
                }
                Existing::Overwrite | Existing::Append => Resolution::Overwrite,
                Existing::Skip => Resolution::Skip,
                Existing::OverwriteOlder => Resolution::OverwriteOlder,
                Existing::Rename => Resolution::Rename(unique_name(dest)),
            };
            let newer = matches!((member.modified, meta.modified()), (Some(s), Ok(t)) if s > t);
            return match resolution {
                Resolution::Overwrite | Resolution::Append => Ok(Some(true)),
                Resolution::OverwriteOlder if newer => Ok(Some(true)),
                Resolution::OverwriteOlder | Resolution::Skip => Ok(None),
                Resolution::Rename(name) => {
                    *dest = name;
                    continue;
                }
                Resolution::Cancel => {
                    self.ctx.cancel();
                    Err(Cancelled)
                }
            };
        }
    }
}

fn make_dir(dest: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dest) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            t!("v cíli je soubor stejného jména", "a file with the same name exists in the target"),
        )),
        Err(_) => fs::create_dir_all(dest),
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    // Only the permissions, never set-uid or set-gid from an archive.
    let bits = mode & 0o777;
    if bits != 0 {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(bits));
    }
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) {}

#[cfg(unix)]
fn make_symlink(link: &Path, dest: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(link, dest)
}

#[cfg(not(unix))]
fn make_symlink(_link: &Path, _dest: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        t!("symbolické odkazy z archivu tu nejde vytvořit", "symbolic links from the archive cannot be created here"),
    ))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::ops::{ErrorChoice, Failure, Progress};

    /// Answers every conflict with `answer` and gives up on errors.
    struct Always(Resolution, usize);

    impl Ui for Always {
        fn progress(&mut self, _: &Progress) {}
        fn conflict(&mut self, _: &Conflict) -> Answer {
            self.1 += 1;
            Answer { resolution: self.0.clone(), for_all: false }
        }
        fn error(&mut self, _: &Failure) -> ErrorChoice {
            ErrorChoice::Skip
        }
    }

    /// A tar with a directory, files, a link and a name that climbs out.
    fn tar_bytes() -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        let mut add = |path: &str, kind: tar::EntryType, data: &[u8], link: Option<&str>| {
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_entry_type(kind);
            header.set_size(data.len() as u64);
            header.set_mode(if kind == tar::EntryType::Directory { 0o755 } else { 0o640 });
            header.set_mtime(1_700_000_000);
            if let Some(link) = link {
                header.set_link_name(link).unwrap();
            }
            header.set_cksum();
            tar.append(&header, data).unwrap();
        };
        add("projekt/", tar::EntryType::Directory, b"", None);
        add("projekt/README.md", tar::EntryType::Regular, b"# Projekt\n", None);
        add("projekt/src/main.rs", tar::EntryType::Regular, b"fn main() {}\n", None);
        add("projekt/zdroje", tar::EntryType::Symlink, b"", Some("src"));
        add("projekt/kopie.md", tar::EntryType::Link, b"", Some("projekt/README.md"));
        add("../utek.txt", tar::EntryType::Regular, b"ven", None);
        tar.into_inner().unwrap()
    }

    fn zip_bytes() -> Vec<u8> {
        use zip::write::SimpleFileOptions;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().unix_permissions(0o644);
        zip.start_file("fotky/2026/leden.jpg", options).unwrap();
        zip.write_all(&[7; 5000]).unwrap();
        zip.start_file("poznámky.txt", options.compression_method(zip::CompressionMethod::Stored)).unwrap();
        zip.write_all(b"ahoj").unwrap();
        zip.add_directory("prázdný/", options).unwrap();
        zip.add_symlink("odkaz", "poznámky.txt", options).unwrap();
        zip.start_file("../utek.txt", options).unwrap();
        zip.write_all(b"ven").unwrap();
        zip.finish().unwrap().into_inner()
    }

    fn names(entries: &[Entry]) -> Vec<String> {
        let mut names: Vec<String> = entries.iter().map(|e| e.display.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn formats_from_names() {
        assert_eq!(format_of("a.TAR.GZ"), Some(Format::Tar(Compression::Gzip)));
        assert_eq!(format_of("a.tzst"), Some(Format::Tar(Compression::Zstd)));
        assert_eq!(format_of("a.tar"), Some(Format::Tar(Compression::None)));
        assert_eq!(format_of("hra.jar"), Some(Format::Zip));
        assert_eq!(format_of(".zip"), None);
        assert_eq!(format_of("a.gz"), None);
    }

    #[test]
    fn tars_in_every_compression() {
        let dir = tempfile::tempdir().unwrap();
        let tar = tar_bytes();
        let mut xz = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        xz.write_all(&tar).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        bz.write_all(&tar).unwrap();
        let files = [
            ("a.tar", tar.clone()),
            ("a.tar.gz", gz.finish().unwrap()),
            ("a.tar.xz", xz.finish().unwrap()),
            ("a.tar.zst", ruzstd::encoding::compress_to_vec(&tar[..], ruzstd::encoding::CompressionLevel::Fastest)),
            ("a.tar.bz2", bz.finish().unwrap()),
        ];
        for (name, bytes) in files {
            let path = dir.path().join(name);
            fs::write(&path, bytes).unwrap();
            // The climbing name is left out.
            assert_eq!(names(&read_dir(&path, Path::new("")).unwrap()), ["projekt"], "{name}");
            let inside = read_dir(&path, Path::new("projekt")).unwrap();
            assert_eq!(names(&inside), ["README.md", "kopie.md", "src", "zdroje"], "{name}");
            let readme = inside.iter().find(|e| e.display == "README.md").unwrap();
            assert_eq!((readme.size, readme.mode & 0o777), (10, 0o640));
            assert_eq!(readme.modified, Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)));
            let link = inside.iter().find(|e| e.display == "zdroje").unwrap();
            assert_eq!(link.kind, EntryKind::Symlink { to_dir: true, broken: false });
            // A link to a directory inside can be entered.
            assert_eq!(names(&read_dir(&path, Path::new("projekt/zdroje")).unwrap()), ["main.rs"], "{name}");
            assert!(read_dir(&path, Path::new("projekt/nic")).is_err());
        }
    }

    #[test]
    fn zip_members_and_split() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dovolená.zip");
        fs::write(&path, zip_bytes()).unwrap();
        let top = read_dir(&path, Path::new("")).unwrap();
        assert_eq!(names(&top), ["fotky", "odkaz", "poznámky.txt", "prázdný"]);
        let link = top.iter().find(|e| e.display == "odkaz").unwrap();
        assert_eq!(link.kind, EntryKind::Symlink { to_dir: false, broken: false });
        assert_eq!(link.link_target.as_deref(), Some(Path::new("poznámky.txt")));
        assert!(read_dir(&path, Path::new("prázdný")).unwrap().is_empty());
        // An implied directory has the time of its contents.
        let photos = top.iter().find(|e| e.display == "fotky").unwrap();
        assert!(photos.modified.is_some());
        let photo = &read_dir(&path, Path::new("fotky/2026")).unwrap()[0];
        assert_eq!((photo.display.as_str(), photo.size), ("leden.jpg", 5000));
        assert!(photo.modified.is_some());

        let inner = path.join("fotky").join("2026");
        assert_eq!(split(&inner), Some((path.clone(), PathBuf::from("fotky").join("2026"))));
        assert_eq!(split(&path), Some((path.clone(), PathBuf::new())));
        assert_eq!(split(dir.path()), None);
        assert_eq!(split(&dir.path().join("nic.zip").join("a")), None);
    }

    #[test]
    fn extracts_a_selection() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.tar.gz");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar_bytes()).unwrap();
        fs::write(&archive, gz.finish().unwrap()).unwrap();
        let out = dir.path().join("ven");
        let inside = archive.join("projekt");
        let sources = [inside.join("README.md"), inside.join("src"), inside.join("kopie.md")];
        let mut ui = Always(Resolution::Skip, 0);
        let report = extract(&sources, &out, Existing::Ask, &Control::default(), &mut ui);
        assert_eq!((report.done, report.errors.len(), report.cancelled), (3, 0, false), "{:?}", report.errors);
        assert_eq!(fs::read_to_string(out.join("README.md")).unwrap(), "# Projekt\n");
        assert_eq!(fs::read_to_string(out.join("src").join("main.rs")).unwrap(), "fn main() {}\n");
        assert_eq!(fs::read_to_string(out.join("kopie.md")).unwrap(), "# Projekt\n");
        let time = fs::metadata(out.join("README.md")).unwrap().modified().unwrap();
        assert_eq!(time, SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000));
        assert!(!dir.path().join("utek.txt").exists());

        // Existing files: skipped, then replaced.
        fs::write(out.join("README.md"), "můj").unwrap();
        let report = extract(&sources[..1], &out, Existing::Ask, &Control::default(), &mut ui);
        assert_eq!((ui.1, report.done), (1, 0));
        assert_eq!(fs::read_to_string(out.join("README.md")).unwrap(), "můj");
        let mut ui = Always(Resolution::Overwrite, 0);
        let report = extract(&sources[..1], &out, Existing::Ask, &Control::default(), &mut ui);
        assert_eq!((ui.1, report.done), (1, 1));
        assert_eq!(fs::read_to_string(out.join("README.md")).unwrap(), "# Projekt\n");
        let leftovers: Vec<_> = fs::read_dir(&out).unwrap().filter_map(Result::ok).map(|e| e.file_name()).collect();
        assert_eq!(leftovers.len(), 3, "{leftovers:?}");
    }

    #[test]
    fn extracts_whole_zip_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        fs::write(&archive, zip_bytes()).unwrap();
        let out = dir.path().join("ven");
        let sources: Vec<_> = ["fotky", "poznámky.txt", "prázdný", "odkaz"].iter().map(|n| archive.join(n)).collect();
        let mut ui = Always(Resolution::Cancel, 0);
        let report = extract(&sources, &out, Existing::Ask, &Control::default(), &mut ui);
        assert_eq!(fs::read(out.join("fotky/2026/leden.jpg")).unwrap(), vec![7; 5000]);
        assert!(out.join("prázdný").is_dir());
        if cfg!(unix) {
            assert_eq!(report.done, 4, "{:?}", report.errors);
            assert_eq!(fs::read_link(out.join("odkaz")).unwrap(), Path::new("poznámky.txt"));
        } else {
            assert_eq!(report.errors.len(), 1);
        }
    }

    #[test]
    fn cancelling_stops_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("a.zip");
        fs::write(&archive, zip_bytes()).unwrap();
        let control = Control::default();
        control.cancel();
        let out = dir.path().join("ven");
        let report = extract(&[archive.join("fotky")], &out, Existing::Ask, &control, &mut Always(Resolution::Skip, 0));
        assert!(report.cancelled);
        assert!(!out.join("fotky/2026/leden.jpg").exists());
    }
}
