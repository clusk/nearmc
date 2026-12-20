//! Making archives and adding to them.
//!
//! The new archive is written to a temporary file next to the target and
//! replaces it only once complete, so a failure or a cancel leaves an
//! existing archive as it was. Adding to an archive writes it anew: what it
//! had is copied over (zip members without unpacking), then the new files.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use std::time::SystemTime;

use nearmc_core::{t, tf};

use super::{Compression, Format, Index, Kind, clean, format_of, index, open_tar, open_zip};
use crate::ops::{
    Answer, Cancelled, Conflict, Control, Ctx, Existing, Report, Resolution, Stop, Ui, describe, unique_name,
};

/// Something to put into the archive.
struct Item {
    path: PathBuf,
    /// Its path inside the archive.
    member: PathBuf,
    meta: Metadata,
    link: Option<PathBuf>,
    /// Which of the sources it comes from.
    source: usize,
}

impl Item {
    fn is_dir(&self) -> bool {
        self.meta.is_dir()
    }

    fn is_symlink(&self) -> bool {
        self.meta.file_type().is_symlink()
    }

    fn size(&self) -> u64 {
        if self.meta.is_file() { self.meta.len() } else { 0 }
    }
}

/// Packs `sources` into `archive`, below `inner` inside it (empty for the
/// top). An existing archive keeps what it has; members of the same name
/// are handled as `existing` says. The format follows the file name.
pub fn pack(
    sources: &[PathBuf],
    archive: &Path,
    inner: &Path,
    existing: Existing,
    control: &Control,
    ui: &mut dyn Ui,
) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let name = archive.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
    let Some(format) = format_of(&name) else {
        ctx.fail(
            archive,
            t!(
                "neznámý formát archivu (podle přípony: .zip, .tar.gz, .tar.xz, .tar.zst, .tar.bz2, .tar)",
                "unknown archive format (by extension: .zip, .tar.gz, .tar.xz, .tar.zst, .tar.bz2, .tar)"
            ),
        );
        return ctx.into_report(0);
    };
    let Some(dir) = archive.parent() else {
        ctx.fail(archive, t!("neplatný název archivu", "invalid archive name"));
        return ctx.into_report(0);
    };
    let temp = unique_name(&dir.join(format!(".{name}.nearmc-part")));
    let mut pack = Pack { ctx, archive, temp: &temp, failed: HashSet::new() };
    let Ok(mut items) = pack.collect(sources, inner) else { return pack.finish(sources.len(), false) };
    let old = if archive.exists() {
        match pack.ctx.attempt(archive, t!("Nelze přečíst archiv", "Cannot read the archive"), |_| index(archive)) {
            Ok(index) => Some(index),
            Err(_) => return pack.finish(sources.len(), false),
        }
    } else {
        None
    };
    let mut dropped = HashSet::new();
    if let Some(old) = &old
        && pack.merge(old, &mut items, &mut dropped, existing).is_err()
    {
        return pack.finish(sources.len(), false);
    }
    pack.ctx.progress.total_items = items.len() as u64;
    pack.ctx.progress.total_bytes = items.iter().map(Item::size).sum();
    let written = match format {
        Format::Zip => pack.zip(old.is_some(), &dropped, &items),
        Format::Tar(compression) => pack.tar(compression, old.is_some(), &dropped, &items),
    };
    let ok = match written {
        Ok(file) => pack.install(file),
        Err(err) => {
            if !pack.ctx.cancelled() {
                pack.ctx.fail(archive, tf!("Nelze zapsat archiv: {}", "Cannot write the archive: {}", describe(&err)));
            }
            false
        }
    };
    pack.finish(sources.len(), ok)
}

struct Pack<'a, 'c> {
    ctx: Ctx<'c>,
    archive: &'a Path,
    temp: &'a Path,
    /// Sources with something that did not get in.
    failed: HashSet<usize>,
}

impl Pack<'_, '_> {
    /// Everything under the sources, parents before their contents.
    fn collect(&mut self, sources: &[PathBuf], inner: &Path) -> Result<Vec<Item>, Cancelled> {
        let mut items = Vec::new();
        for (source, path) in sources.iter().enumerate() {
            let Some(name) = path.file_name() else {
                self.ctx.fail(path, t!("neplatný název zdroje", "invalid source name"));
                self.failed.insert(source);
                continue;
            };
            self.walk(path, &inner.join(name), source, &mut items)?;
        }
        Ok(items)
    }

    fn walk(&mut self, path: &Path, member: &Path, source: usize, items: &mut Vec<Item>) -> Result<(), Cancelled> {
        if !self.ctx.proceed() {
            return Err(Cancelled);
        }
        // The archive must not swallow itself.
        if path == self.archive || path == self.temp {
            return Ok(());
        }
        let meta = match self.ctx.attempt(path, t!("Nelze přečíst", "Cannot read"), |_| fs::symlink_metadata(path)) {
            Ok(meta) => meta,
            Err(Stop::Cancel) => return Err(Cancelled),
            Err(_) => {
                self.failed.insert(source);
                return Ok(());
            }
        };
        let kind = meta.file_type();
        if !(kind.is_file() || kind.is_dir() || kind.is_symlink()) {
            self.ctx.fail(
                path,
                t!("zvláštní soubor (roura, zařízení) se nebalí", "special files (pipes, devices) are not packed"),
            );
            self.failed.insert(source);
            return Ok(());
        }
        let link = if kind.is_symlink() { fs::read_link(path).ok() } else { None };
        let is_dir = kind.is_dir();
        items.push(Item { path: path.to_path_buf(), member: member.to_path_buf(), meta, link, source });
        if is_dir {
            let names =
                match self.ctx.attempt(path, t!("Nelze přečíst adresář", "Cannot read folder"), |_| sorted(path)) {
                    Ok(names) => names,
                    Err(Stop::Cancel) => return Err(Cancelled),
                    Err(_) => {
                        self.failed.insert(source);
                        return Ok(());
                    }
                };
            for name in names {
                self.walk(&path.join(&name), &member.join(&name), source, items)?;
            }
        }
        Ok(())
    }

    /// Decides about members already in the archive: an old one is
    /// `dropped`, or the new item is left out or renamed.
    fn merge(
        &mut self,
        old: &Index,
        items: &mut Vec<Item>,
        dropped: &mut HashSet<PathBuf>,
        mut existing: Existing,
    ) -> Result<(), Cancelled> {
        let at: HashMap<&Path, usize> = old.members.iter().enumerate().map(|(i, m)| (m.path.as_path(), i)).collect();
        let mut taken: HashSet<PathBuf> = old.members.iter().map(|m| m.path.clone()).collect();
        let mut keep = Vec::with_capacity(items.len());
        // A directory left out takes its contents along.
        let mut skipped: Vec<PathBuf> = Vec::new();
        for mut item in items.drain(..) {
            if skipped.iter().any(|s| item.path.starts_with(s)) {
                continue;
            }
            let Some(&i) = at.get(item.member.as_path()) else {
                taken.insert(item.member.clone());
                keep.push(item);
                continue;
            };
            let member = &old.members[i];
            let both_dirs = member.kind == Kind::Dir && item.is_dir();
            if both_dirs {
                // Merged: the directory stays, its contents are checked one by one.
                keep.push(item);
                continue;
            }
            if member.kind == Kind::Dir || item.is_dir() {
                self.ctx.fail(
                    &item.path,
                    t!(
                        "v archivu je pod tímto jménem jiný druh položky",
                        "the archive already has a different kind of item under this name"
                    ),
                );
                self.failed.insert(item.source);
                skipped.push(item.path);
                continue;
            }
            let resolution = match existing {
                Existing::Ask => {
                    let conflict = Conflict {
                        source: item.path.clone(),
                        target: self.archive.join(&item.member),
                        source_size: item.size(),
                        source_modified: item.meta.modified().ok(),
                        target_size: member.size,
                        target_modified: member.modified,
                        can_append: false,
                    };
                    let Answer { resolution, for_all } = self.ctx.conflict(&conflict);
                    if for_all {
                        existing = match resolution {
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
                Existing::Rename => Resolution::Rename(PathBuf::new()),
            };
            let newer = matches!((item.meta.modified(), member.modified), (Ok(s), Some(t)) if s > t);
            match resolution {
                Resolution::Overwrite | Resolution::Append => {
                    dropped.insert(member.path.clone());
                    keep.push(item);
                }
                Resolution::OverwriteOlder if newer => {
                    dropped.insert(member.path.clone());
                    keep.push(item);
                }
                Resolution::OverwriteOlder | Resolution::Skip => {}
                Resolution::Rename(_) => {
                    item.member = free_name(&item.member, &taken);
                    taken.insert(item.member.clone());
                    keep.push(item);
                }
                Resolution::Cancel => {
                    self.ctx.cancel();
                    return Err(Cancelled);
                }
            }
        }
        *items = keep;
        Ok(())
    }

    fn create(&mut self) -> io::Result<File> {
        File::options().write(true).create_new(true).open(self.temp)
    }

    fn zip(&mut self, has_old: bool, dropped: &HashSet<PathBuf>, items: &[Item]) -> io::Result<File> {
        let mut zip = zip::ZipWriter::new(BufWriter::new(self.create()?));
        if has_old {
            let mut old = open_zip(self.archive)?;
            for i in 0..old.len() {
                let file = old.by_index_raw(i).map_err(super::bad)?;
                if file.enclosed_name().as_deref().and_then(clean).is_some_and(|p| dropped.contains(&p)) {
                    continue;
                }
                zip.raw_copy_file(file).map_err(super::bad)?;
            }
        }
        for item in items {
            self.check()?;
            let name = zip_name(&item.member);
            self.ctx.begin(&item.path, Some(&self.archive.join(&item.member)), item.size());
            let options = zip::write::SimpleFileOptions::default()
                .last_modified_time(item.meta.modified().ok().and_then(zip_time).unwrap_or_default())
                .unix_permissions(unix_mode(&item.meta));
            if item.is_dir() {
                zip.add_directory(name, options).map_err(super::bad)?;
            } else if item.is_symlink() {
                let target = item.link.as_deref().map_or_default(|l| l.to_string_lossy().replace('\\', "/"));
                zip.add_symlink(name, target, options).map_err(super::bad)?;
            } else {
                let Some(mut file) = self.open(item)? else { continue };
                let options = options
                    .compression_method(zip::CompressionMethod::Deflated)
                    .large_file(item.size() >= u64::from(u32::MAX));
                zip.start_file(name, options).map_err(super::bad)?;
                io::copy(&mut Counted { inner: &mut file, ctx: &mut self.ctx }, &mut zip)?;
            }
            self.ctx.finish();
        }
        let out = zip.finish().map_err(super::bad)?;
        out.into_inner().map_err(io::IntoInnerError::into_error)
    }

    fn tar(
        &mut self,
        compression: Compression,
        has_old: bool,
        dropped: &HashSet<PathBuf>,
        items: &[Item],
    ) -> io::Result<File> {
        let sink = Sink::new(compression, self.create()?)?;
        let mut tar = tar::Builder::new(sink);
        tar.mode(tar::HeaderMode::Complete);
        tar.follow_symlinks(false);
        if has_old {
            let mut old = open_tar(self.archive, compression)?;
            for entry in old.entries()? {
                self.check()?;
                let mut entry = entry?;
                let path = entry.path()?.into_owned();
                if clean(&path).is_some_and(|p| dropped.contains(&p)) {
                    continue;
                }
                let mut header = entry.header().clone();
                match header.entry_type() {
                    tar::EntryType::Symlink | tar::EntryType::Link => {
                        let link = entry.link_name()?.map_or_default(std::borrow::Cow::into_owned);
                        tar.append_link(&mut header, &path, &link)?;
                    }
                    _ => tar.append_data(&mut header, &path, &mut entry)?,
                }
            }
        }
        for item in items {
            self.check()?;
            self.ctx.begin(&item.path, Some(&self.archive.join(&item.member)), item.size());
            let mut header = tar::Header::new_gnu();
            header.set_metadata_in_mode(&item.meta, tar::HeaderMode::Complete);
            if item.is_symlink() {
                header.set_size(0);
                let link = item.link.clone().unwrap_or_default();
                tar.append_link(&mut header, &item.member, &link)?;
            } else if item.is_dir() {
                tar.append_data(&mut header, &item.member, io::empty())?;
            } else {
                let Some(mut file) = self.open(item)? else { continue };
                // The size the header promises is what gets written.
                header.set_size(item.size());
                let mut data = Counted { inner: &mut file, ctx: &mut self.ctx }.take(item.size());
                tar.append_data(&mut header, &item.member, Padded { inner: &mut data, left: item.size() })?;
            }
            self.ctx.finish();
        }
        tar.into_inner()?.finish()
    }

    /// Opens a file to pack; `None` when the user skipped it.
    fn open(&mut self, item: &Item) -> io::Result<Option<File>> {
        match self.ctx.attempt(&item.path, t!("Nelze otevřít", "Cannot open"), |_| File::open(&item.path)) {
            Ok(file) => Ok(Some(file)),
            Err(Stop::Cancel) => Err(cancelled()),
            Err(_) => {
                self.failed.insert(item.source);
                self.ctx.finish();
                Ok(None)
            }
        }
    }

    fn check(&self) -> io::Result<()> {
        if self.ctx.proceed() { Ok(()) } else { Err(cancelled()) }
    }

    /// The complete temporary file takes the archive's place.
    fn install(&mut self, file: File) -> bool {
        let result = file.sync_all().and_then(|()| {
            if let Ok(meta) = fs::metadata(self.archive) {
                let _ = fs::set_permissions(self.temp, meta.permissions());
            }
            drop(file);
            fs::rename(self.temp, self.archive)
        });
        match result {
            Ok(()) => true,
            Err(err) => {
                self.ctx
                    .fail(self.archive, tf!("Nelze uložit archiv: {}", "Cannot save the archive: {}", describe(&err)));
                false
            }
        }
    }

    fn finish(self, sources: usize, ok: bool) -> Report {
        if !ok {
            let _ = fs::remove_file(self.temp);
        }
        let done = if ok { (0..sources).filter(|s| !self.failed.contains(s)).count() } else { 0 };
        self.ctx.into_report(done)
    }
}

fn cancelled() -> io::Error {
    // Not `Interrupted`: `io::copy` would just try again.
    io::Error::other(t!("přerušeno", "interrupted"))
}

/// Names in a directory, sorted.
fn sorted(dir: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    let mut names = fs::read_dir(dir)?.map(|e| e.map(|e| e.file_name())).collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

/// `name (2).ext` and so on: the first that is not `taken`.
fn free_name(member: &Path, taken: &HashSet<PathBuf>) -> PathBuf {
    let stem = member.file_stem().map_or_default(|s| s.to_string_lossy().into_owned());
    let ext = member.extension().map_or_default(|e| format!(".{}", e.to_string_lossy()));
    (1..=u32::MAX)
        .map(|n| member.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or_else(|| member.to_path_buf())
}

/// A member path with `/` between the parts, as zip wants it.
fn zip_name(member: &Path) -> String {
    member.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// A system time as a zip time (local; zip cannot go before 1980).
fn zip_time(time: SystemTime) -> Option<zip::DateTime> {
    use chrono::{Datelike, Local, Timelike};
    let local: chrono::DateTime<Local> = time.into();
    let field = |n: u32| u8::try_from(n).ok();
    zip::DateTime::from_date_and_time(
        u16::try_from(local.year()).ok()?,
        field(local.month())?,
        field(local.day())?,
        field(local.hour())?,
        field(local.minute())?,
        field(local.second())?,
    )
    .ok()
}

#[cfg(unix)]
fn unix_mode(meta: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn unix_mode(meta: &Metadata) -> u32 {
    match (meta.is_dir(), meta.permissions().readonly()) {
        (true, _) => 0o755,
        (false, true) => 0o444,
        (false, false) => 0o644,
    }
}

/// Counts what is read into the progress; stops when cancelled.
struct Counted<'r, 'c, 'u> {
    inner: &'r mut dyn Read,
    ctx: &'c mut Ctx<'u>,
}

impl Read for Counted<'_, '_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.ctx.proceed() {
            return Err(cancelled());
        }
        let n = self.inner.read(buf)?;
        self.ctx.add_bytes(n as u64);
        Ok(n)
    }
}

/// A file that got shorter while packed still fills the size its tar
/// header promised (with zeros), so the archive stays readable.
struct Padded<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Padded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Ok(0);
        }
        let mut n = self.inner.read(buf)?;
        if n == 0 {
            n = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
            buf[..n].fill(0);
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// Where tar data goes: the file, maybe through a compressor.
enum Sink {
    Plain(BufWriter<File>),
    Gzip(flate2::write::GzEncoder<BufWriter<File>>),
    Xz(Box<lzma_rust2::XzWriter<BufWriter<File>>>),
    Bzip2(bzip2::write::BzEncoder<BufWriter<File>>),
    /// The zstd encoder pulls its input: it runs in a thread at the other
    /// end of a pipe.
    Zstd(io::PipeWriter, JoinHandle<io::Result<File>>),
}

impl Sink {
    fn new(compression: Compression, file: File) -> io::Result<Self> {
        let out = BufWriter::new(file);
        Ok(match compression {
            Compression::None => Self::Plain(out),
            Compression::Gzip => Self::Gzip(flate2::write::GzEncoder::new(out, flate2::Compression::default())),
            Compression::Xz => {
                Self::Xz(Box::new(lzma_rust2::XzWriter::new(out, lzma_rust2::XzOptions::with_preset(6))?))
            }
            Compression::Bzip2 => Self::Bzip2(bzip2::write::BzEncoder::new(out, bzip2::Compression::default())),
            Compression::Zstd => {
                let (reader, writer) = io::pipe()?;
                let worker = thread::spawn(move || {
                    let mut out = out;
                    ruzstd::encoding::compress(reader, &mut out, ruzstd::encoding::CompressionLevel::Fastest);
                    out.into_inner().map_err(io::IntoInnerError::into_error)
                });
                Self::Zstd(writer, worker)
            }
        })
    }

    fn finish(self) -> io::Result<File> {
        let out = match self {
            Self::Plain(out) => out,
            Self::Gzip(encoder) => encoder.finish()?,
            Self::Xz(encoder) => encoder.finish()?,
            Self::Bzip2(encoder) => encoder.finish()?,
            Self::Zstd(writer, worker) => {
                drop(writer);
                return worker.join().unwrap_or_else(|_| {
                    Err(io::Error::other(t!("kompresor zstd selhal", "the zstd compressor failed")))
                });
            }
        };
        out.into_inner().map_err(io::IntoInnerError::into_error)
    }
}

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(out) => out.write(buf),
            Self::Gzip(encoder) => encoder.write(buf),
            Self::Xz(encoder) => encoder.write(buf),
            Self::Bzip2(encoder) => encoder.write(buf),
            Self::Zstd(writer, _) => writer.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(out) => out.flush(),
            Self::Gzip(encoder) => encoder.flush(),
            Self::Xz(encoder) => encoder.flush(),
            Self::Bzip2(encoder) => encoder.flush(),
            Self::Zstd(writer, _) => writer.flush(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{extract, read_dir};
    use super::*;
    use crate::ops::{ErrorChoice, Failure, Progress};

    /// Answers every conflict with the next answer (or cancels).
    #[derive(Default)]
    struct Script(Vec<Resolution>, usize);

    impl Ui for Script {
        fn progress(&mut self, _: &Progress) {}
        fn conflict(&mut self, _: &Conflict) -> Answer {
            self.1 += 1;
            let resolution = if self.0.is_empty() { Resolution::Cancel } else { self.0.remove(0) };
            Answer { resolution, for_all: false }
        }
        fn error(&mut self, _: &Failure) -> ErrorChoice {
            ErrorChoice::Skip
        }
    }

    fn tree(root: &Path) -> PathBuf {
        let project = root.join("projekt");
        fs::create_dir_all(project.join("src/prázdný")).unwrap();
        fs::write(project.join("README.md"), "# Projekt\n").unwrap();
        fs::write(project.join("src/main.rs"), "fn main() {}\n".repeat(500)).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("src", project.join("zdroje")).unwrap();
        project
    }

    fn names(archive: &Path, inner: &str) -> Vec<String> {
        let mut names: Vec<String> =
            read_dir(archive, Path::new(inner)).unwrap().into_iter().map(|e| e.display).collect();
        names.sort();
        names
    }

    fn run(sources: &[PathBuf], archive: &Path, inner: &str, ui: &mut Script) -> Report {
        pack(sources, archive, Path::new(inner), Existing::Ask, &Control::default(), ui)
    }

    #[test]
    fn every_format_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let project = tree(dir.path());
        for name in ["a.zip", "a.tar", "a.tar.gz", "a.tar.xz", "a.tar.zst", "a.tar.bz2"] {
            let archive = dir.path().join(name);
            let report = run(std::slice::from_ref(&project), &archive, "", &mut Script::default());
            assert_eq!((report.done, report.errors.len()), (1, 0), "{name}: {:?}", report.errors);
            let mut expected = vec!["README.md", "src"];
            if cfg!(unix) {
                expected.push("zdroje");
            }
            assert_eq!(names(&archive, "projekt"), expected, "{name}");
            assert_eq!(names(&archive, "projekt/src"), ["main.rs", "prázdný"], "{name}");
            let out = dir.path().join(format!("ven-{name}"));
            let report =
                extract(&[archive.join("projekt")], &out, Existing::Ask, &Control::default(), &mut Script::default());
            assert!(report.errors.is_empty(), "{name}: {:?}", report.errors);
            let main = fs::read_to_string(out.join("projekt/src/main.rs")).unwrap();
            assert_eq!(main, "fn main() {}\n".repeat(500), "{name}");
            let original = fs::metadata(project.join("README.md")).unwrap().modified().unwrap();
            let unpacked = fs::metadata(out.join("projekt/README.md")).unwrap().modified().unwrap();
            let apart = original.duration_since(unpacked).unwrap_or_else(|e| e.duration());
            assert!(apart.as_secs() <= 2, "{name}: {apart:?}");
            #[cfg(unix)]
            assert_eq!(fs::read_link(out.join("projekt/zdroje")).unwrap(), Path::new("src"), "{name}");
            // No temporary file is left behind.
            assert!(
                !fs::read_dir(dir.path()).unwrap().any(|e| e
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("nearmc-part"))
            );
        }
    }

    #[test]
    fn adding_asks_about_members_of_the_same_name() {
        for name in ["a.zip", "a.tar.gz"] {
            let dir = tempfile::tempdir().unwrap();
            let archive = dir.path().join(name);
            let (one, two) = (dir.path().join("jedna.txt"), dir.path().join("dva.txt"));
            fs::write(&one, "1").unwrap();
            fs::write(&two, "2").unwrap();
            run(&[one.clone(), two.clone()], &archive, "", &mut Script::default());
            fs::write(&one, "jedna nová").unwrap();
            fs::write(&two, "dva nová").unwrap();
            let three = dir.path().join("tři.txt");
            fs::write(&three, "3").unwrap();

            // Overwrite one, skip two, add three; nothing else changes.
            let mut ui = Script(vec![Resolution::Overwrite, Resolution::Skip], 0);
            let report = run(&[one.clone(), two.clone(), three], &archive, "", &mut ui);
            assert_eq!((ui.1, report.done), (2, 3), "{name}: {:?}", report.errors);
            assert_eq!(names(&archive, ""), ["dva.txt", "jedna.txt", "tři.txt"], "{name}");
            let out = dir.path().join("ven");
            let sources: Vec<_> = ["jedna.txt", "dva.txt"].iter().map(|n| archive.join(n)).collect();
            extract(&sources, &out, Existing::Overwrite, &Control::default(), &mut Script::default());
            assert_eq!(fs::read_to_string(out.join("jedna.txt")).unwrap(), "jedna nová", "{name}");
            assert_eq!(fs::read_to_string(out.join("dva.txt")).unwrap(), "2", "{name}");

            // Rename keeps both.
            let mut ui = Script(vec![Resolution::Rename(PathBuf::new())], 0);
            run(std::slice::from_ref(&one), &archive, "", &mut ui);
            assert_eq!(names(&archive, ""), ["dva.txt", "jedna (1).txt", "jedna.txt", "tři.txt"], "{name}");

            // Cancel leaves the archive as it was.
            let before = fs::read(&archive).unwrap();
            let report = run(&[one], &archive, "", &mut Script::default());
            assert!(report.cancelled);
            assert_eq!(fs::read(&archive).unwrap(), before, "{name}");
        }
    }

    #[test]
    fn into_a_directory_inside_and_not_into_itself() {
        let dir = tempfile::tempdir().unwrap();
        let project = tree(dir.path());
        let archive = project.join("záloha.tar.zst");
        let report = run(std::slice::from_ref(&project), &archive, "", &mut Script::default());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(!names(&archive, "projekt").contains(&"záloha.tar.zst".to_string()));

        let note = dir.path().join("poznámka.txt");
        fs::write(&note, "ahoj").unwrap();
        let report = run(std::slice::from_ref(&note), &archive, "projekt/src", &mut Script::default());
        assert_eq!(report.done, 1, "{:?}", report.errors);
        assert_eq!(names(&archive, "projekt/src"), ["main.rs", "poznámka.txt", "prázdný"]);

        let report = run(&[note], &dir.path().join("a.rar"), "", &mut Script::default());
        assert!(report.errors[0].1.contains("neznámý formát"));
    }
}
