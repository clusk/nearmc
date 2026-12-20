//! Copying, moving and deleting where a server is involved: downloads,
//! uploads, and copies between servers (through this computer). Both ends
//! are a [`Place`], so one implementation serves every direction.
//!
//! The safety rules of the local operations hold here too: nothing is
//! overwritten unless the user said so, replaced content goes to a temporary
//! name first, and a move deletes a source only after its copy is complete.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use nearmc_core::t;
use nearmc_net::remote::{Kind as NetKind, Remote};

use super::data::interrupted;
use super::{Answer, Cancelled, Conflict, Control, Ctx, Existing, Mode, Report, Resolution, TreeSize, Ui, step};
use crate::remote as paths;

/// Pieces of this size go over the network.
const BUF: usize = 256 << 10;

/// One end of an operation: on this computer or on a server.
#[derive(Clone)]
pub(crate) enum Place {
    Local(PathBuf),
    Remote { connection: Arc<Remote>, path: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

/// What is at a place.
#[derive(Clone, Copy, Debug)]
struct Info {
    kind: Kind,
    size: u64,
    modified: Option<SystemTime>,
    mode: u32,
}

impl Place {
    fn of(path: &Path) -> io::Result<Self> {
        if paths::is_remote(path) {
            let (connection, path) = paths::connection(path)?;
            Ok(Self::Remote { connection, path })
        } else {
            Ok(Self::Local(path.to_path_buf()))
        }
    }

    /// The path as the panels show it.
    fn shown(&self) -> PathBuf {
        match self {
            Self::Local(path) => path.clone(),
            Self::Remote { connection, path } => paths::path_of(connection.name(), path),
        }
    }

    fn name(&self) -> Option<String> {
        match self {
            Self::Local(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()),
            Self::Remote { path, .. } => {
                Some(nearmc_net::remote::file_name(path)).filter(|n| !n.is_empty() && path != "/")
            }
        }
    }

    fn join(&self, name: &str) -> Self {
        match self {
            Self::Local(path) => Self::Local(path.join(name)),
            Self::Remote { connection, path } => {
                Self::Remote { connection: Arc::clone(connection), path: paths::join(path, name) }
            }
        }
    }

    /// The same place under another name, in the same directory.
    fn sibling(&self, name: &str) -> Self {
        match self {
            Self::Local(path) => Self::Local(path.with_file_name(name)),
            Self::Remote { connection, path } => {
                let dir = path.rsplit_once('/').map_or("/", |(d, _)| if d.is_empty() { "/" } else { d });
                Self::Remote { connection: Arc::clone(connection), path: paths::join(dir, name) }
            }
        }
    }

    fn same_server(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Remote { connection: a, .. }, Self::Remote { connection: b, .. }) => a.name() == b.name(),
            _ => false,
        }
    }

    fn lstat(&self) -> io::Result<Info> {
        match self {
            Self::Local(path) => fs::symlink_metadata(path).map(|meta| local_info(&meta)),
            Self::Remote { connection, path } => connection.lstat(path).map(|e| remote_info(&e)),
        }
    }

    /// Links followed.
    fn stat(&self) -> io::Result<Info> {
        match self {
            Self::Local(path) => fs::metadata(path).map(|meta| local_info(&meta)),
            Self::Remote { connection, path } => connection.stat(path).map(|e| remote_info(&e)),
        }
    }

    fn exists(&self) -> bool {
        self.lstat().is_ok()
    }

    /// Names inside a directory, sorted.
    fn list(&self) -> io::Result<Vec<String>> {
        let mut names: Vec<String> = match self {
            Self::Local(path) => fs::read_dir(path)?
                .map(|item| item.map(|i| i.file_name().to_string_lossy().into_owned()))
                .collect::<io::Result<_>>()?,
            Self::Remote { connection, path } => connection.list(path)?.into_iter().map(|e| e.name).collect(),
        };
        names.sort();
        Ok(names)
    }

    fn mkdir(&self) -> io::Result<()> {
        match self {
            Self::Local(path) => fs::create_dir(path),
            Self::Remote { connection, path } => connection.mkdir(path),
        }
    }

    fn remove_file(&self) -> io::Result<()> {
        match self {
            Self::Local(path) => fs::remove_file(path),
            Self::Remote { connection, path } => connection.remove_file(path),
        }
    }

    fn remove_dir(&self) -> io::Result<()> {
        match self {
            Self::Local(path) => fs::remove_dir(path),
            Self::Remote { connection, path } => connection.remove_dir(path),
        }
    }

    /// Renames to `to` on the same side, replacing it where the side allows
    /// (SFTP does not: the old one goes first).
    fn replace(&self, to: &Self) -> io::Result<()> {
        match (self, to) {
            (Self::Local(from), Self::Local(to)) => fs::rename(from, to),
            (Self::Remote { connection, path: from }, Self::Remote { path: to, .. }) => {
                if connection.lstat(to).is_ok() {
                    connection.remove_file(to)?;
                }
                connection.rename(from, to)
            }
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                t!("přejmenovat lze jen na jednom místě", "can only rename within one location"),
            )),
        }
    }

    /// Renames to a free `to` on the same server.
    fn rename(&self, to: &Self) -> io::Result<()> {
        match (self, to) {
            (Self::Remote { connection, path: from }, Self::Remote { path: to, .. }) => connection.rename(from, to),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                t!("přejmenovat lze jen na jednom serveru", "can only rename within one server"),
            )),
        }
    }

    fn read_link(&self) -> io::Result<String> {
        match self {
            Self::Local(path) => fs::read_link(path).map(|t| t.to_string_lossy().into_owned()),
            Self::Remote { connection, path } => connection.read_link(path),
        }
    }

    fn symlink(&self, target: &str) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Self::Local(path) => std::os::unix::fs::symlink(target, path),
            #[cfg(not(unix))]
            Self::Local(_) => {
                let _ = target;
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    t!("symbolický odkaz tu vytvořit neumím", "cannot create a symbolic link here"),
                ))
            }
            Self::Remote { connection, path } => connection.symlink(path, target),
        }
    }

    fn reader(&self) -> io::Result<Box<dyn Read>> {
        Ok(match self {
            Self::Local(path) => Box::new(File::open(path)?),
            Self::Remote { connection, path } => Box::new(connection.open(path)?),
        })
    }

    /// A new file (it must not exist), or the end of an existing one.
    fn writer(&self, append: bool) -> io::Result<Box<dyn Write>> {
        Ok(match self {
            Self::Local(path) => {
                let mut options = OpenOptions::new();
                if append {
                    options.append(true);
                } else {
                    options.write(true).create_new(true);
                }
                Box::new(options.open(path)?)
            }
            Self::Remote { connection, path } if append => Box::new(connection.append(path)?),
            Self::Remote { connection, path } => Box::new(connection.create(path, true)?),
        })
    }

    /// Gives the file the permission bits (where they mean something) and
    /// time of the source. Failures do not matter.
    fn set_attributes(&self, info: &Info) {
        match self {
            Self::Local(path) => {
                #[cfg(unix)]
                if info.mode != 0 {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(path, fs::Permissions::from_mode(info.mode & 0o7777));
                }
                if let (Some(time), Kind::File) = (info.modified, info.kind)
                    && let Ok(file) = OpenOptions::new().write(true).open(path)
                {
                    let _ = file.set_modified(time);
                }
            }
            Self::Remote { connection, path } => {
                let mode = Some(info.mode).filter(|m| *m != 0);
                let time = if info.kind == Kind::File { info.modified } else { None };
                let _ = connection.set_attributes(path, mode, time);
            }
        }
    }
}

fn local_info(meta: &fs::Metadata) -> Info {
    let kind = if meta.file_type().is_symlink() {
        Kind::Symlink
    } else if meta.is_dir() {
        Kind::Dir
    } else if meta.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    #[cfg(unix)]
    let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
    #[cfg(not(unix))]
    let mode = 0;
    Info { kind, size: meta.len(), modified: meta.modified().ok(), mode }
}

fn remote_info(entry: &nearmc_net::RemoteEntry) -> Info {
    let kind = match entry.kind {
        NetKind::File => Kind::File,
        NetKind::Dir => Kind::Dir,
        NetKind::Symlink => Kind::Symlink,
        NetKind::Other => Kind::Other,
    };
    Info { kind, size: entry.size, modified: entry.modified, mode: entry.mode }
}

/// Copies or moves `sources` to `target`. Paths are local or `sftp://…`;
/// their connections must be open.
///
/// Like [`super::transfer`]: with `into` or several sources `target` is a
/// directory (created when missing); an existing directory is entered too;
/// otherwise `target` is the new name of the single source.
#[allow(clippy::too_many_lines, reason = "one pass of checks, in order")]
pub fn transfer(
    sources: &[PathBuf],
    target: &Path,
    into: bool,
    mode: Mode,
    existing: Existing,
    control: &Control,
    ui: &mut dyn Ui,
) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let Ok(target_place) = ctx.attempt(target, t!("Nelze se připojit", "Cannot connect"), |_| Place::of(target))
    else {
        return ctx.into_report(0);
    };
    let is_dir = target_place.stat().is_ok_and(|i| i.kind == Kind::Dir);
    let into = into || sources.len() > 1;
    if into
        && !is_dir
        && ctx.attempt(target, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| target_place.mkdir()).is_err()
    {
        return ctx.into_report(0);
    }
    let into = into || is_dir;
    let mut pending = Vec::new();
    for source in sources {
        let Ok(place) = ctx.attempt(source, t!("Nelze se připojit", "Cannot connect"), |_| Place::of(source)) else {
            continue;
        };
        let Some(name) = place.name() else {
            ctx.fail(source, t!("neplatný název zdroje", "invalid source name"));
            continue;
        };
        let dest = if into { target_place.join(&name) } else { target_place.clone() };
        if let (Place::Local(a), Place::Local(b)) = (&place, &dest)
            && a == b
        {
            ctx.fail(source, t!("zdroj a cíl jsou totéž", "source and target are the same"));
            continue;
        }
        if place.same_server(&dest) {
            let (Place::Remote { path: from, .. }, Place::Remote { path: to, .. }) = (&place, &dest) else { continue };
            if from == to {
                ctx.fail(source, t!("zdroj a cíl jsou totéž", "source and target are the same"));
                continue;
            }
            if to.starts_with(&format!("{from}/")) {
                ctx.fail(source, t!("adresář nelze kopírovat do sebe sama", "cannot copy a folder into itself"));
                continue;
            }
        }
        pending.push((place, dest));
    }
    let mut done = 0;
    // A move on one server is a rename where the target is free.
    if mode == Mode::Move {
        pending.retain(|(source, dest)| {
            let renamed = source.same_server(dest) && !dest.exists() && source.rename(dest).is_ok();
            done += usize::from(renamed);
            !renamed
        });
    }
    let mut total = TreeSize::default();
    for (source, _) in &pending {
        total += measure(source, control);
    }
    ctx.progress.total_items = total.items();
    ctx.progress.total_bytes = total.bytes;
    let mut job = Job { ctx, mode, existing };
    for (source, dest) in &pending {
        match job.put(source, dest) {
            Ok(complete) => done += usize::from(complete),
            Err(Cancelled) => break,
        }
    }
    job.ctx.into_report(done)
}

/// Deletes `paths` (all on servers, or local). Links are removed, never
/// what they point to.
pub fn delete(paths: &[PathBuf], control: &Control, ui: &mut dyn Ui) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let mut places = Vec::new();
    for path in paths {
        if let Ok(place) = ctx.attempt(path, t!("Nelze se připojit", "Cannot connect"), |_| Place::of(path)) {
            places.push(place);
        }
    }
    let mut total = TreeSize::default();
    for place in &places {
        total += measure(place, control);
    }
    ctx.progress.total_items = total.items();
    let mut done = 0;
    for place in &places {
        match remove(&mut ctx, place) {
            Ok(complete) => done += usize::from(complete),
            Err(Cancelled) => break,
        }
    }
    ctx.into_report(done)
}

fn remove(ctx: &mut Ctx<'_>, place: &Place) -> Result<bool, Cancelled> {
    if !ctx.proceed() {
        return Err(Cancelled);
    }
    let shown = place.shown();
    ctx.begin(&shown, None, 0);
    let info = step!(ctx.attempt(&shown, t!("Nelze zjistit", "Cannot get information"), |_| place.lstat()));
    if info.kind != Kind::Dir {
        step!(ctx.attempt(&shown, t!("Nelze smazat", "Cannot delete"), |_| place.remove_file()));
        ctx.finish();
        return Ok(true);
    }
    let names = step!(ctx.attempt(&shown, t!("Nelze číst adresář", "Cannot read folder"), |_| place.list()));
    let mut complete = true;
    for name in names {
        complete &= remove(ctx, &place.join(&name))?;
    }
    if complete {
        step!(ctx.attempt(&shown, t!("Nelze smazat adresář", "Cannot delete folder"), |_| place.remove_dir()));
    }
    ctx.finish();
    Ok(complete)
}

/// Everything under a place, for the progress totals.
fn measure(place: &Place, control: &Control) -> TreeSize {
    let mut size = TreeSize::default();
    let mut pending = vec![place.clone()];
    while let Some(place) = pending.pop() {
        if control.is_cancelled() {
            break;
        }
        match place.lstat() {
            Ok(info) if info.kind == Kind::Dir => {
                size.dirs += 1;
                pending.extend(place.list().unwrap_or_default().iter().map(|n| place.join(n)));
            }
            Ok(info) => {
                size.files += 1;
                if info.kind == Kind::File {
                    size.bytes += info.size;
                }
            }
            Err(_) => size.files += 1,
        }
    }
    size
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Put {
    New,
    Replace,
    Append,
    Skip,
}

struct Job<'a> {
    ctx: Ctx<'a>,
    mode: Mode,
    existing: Existing,
}

impl Job<'_> {
    /// One entry; `Ok(true)` when all of it arrived.
    fn put(&mut self, src: &Place, dst: &Place) -> Result<bool, Cancelled> {
        if !self.ctx.proceed() {
            return Err(Cancelled);
        }
        let shown = src.shown();
        let info = step!(self.ctx.attempt(&shown, t!("Nelze zjistit", "Cannot get information"), |_| src.lstat()));
        match info.kind {
            Kind::Dir => self.put_dir(src, dst, &info),
            Kind::Symlink => self.put_link(src, dst, &info),
            Kind::File => self.put_file(src, dst, &info),
            Kind::Other => {
                self.ctx.begin(&shown, Some(&dst.shown()), 0);
                self.ctx.fail(&shown, t!("zvláštní soubor nejde přenést", "special files cannot be transferred"));
                self.ctx.finish();
                Ok(false)
            }
        }
    }

    fn put_dir(&mut self, src: &Place, dst: &Place, info: &Info) -> Result<bool, Cancelled> {
        let (shown, target) = (src.shown(), dst.shown());
        self.ctx.begin(&shown, Some(&target), 0);
        let created = step!(self.ctx.attempt(&target, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| {
            match dst.lstat() {
                Ok(existing) if existing.kind == Kind::Dir => Ok(false),
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    t!("v cíli je soubor stejného jména", "a file with the same name exists in the target"),
                )),
                Err(_) => dst.mkdir().map(|()| true),
            }
        }));
        self.ctx.finish();
        let names = step!(self.ctx.attempt(&shown, t!("Nelze číst adresář", "Cannot read folder"), |_| src.list()));
        let mut complete = true;
        for name in names {
            complete &= self.put(&src.join(&name), &dst.join(&name))?;
        }
        if created {
            dst.set_attributes(info);
        }
        if complete && self.mode == Mode::Move {
            step!(
                self.ctx.attempt(&shown, t!("Nelze odstranit zdroj", "Cannot remove the source"), |_| src.remove_dir())
            );
        }
        Ok(complete)
    }

    fn put_link(&mut self, src: &Place, dst: &Place, info: &Info) -> Result<bool, Cancelled> {
        let (shown, target) = (src.shown(), dst.shown());
        // Where links cannot be made (Windows), the content comes instead.
        if cfg!(not(unix)) && matches!(dst, Place::Local(_)) {
            return match src.stat() {
                Ok(real) if real.kind == Kind::Dir => self.put_dir(src, dst, &real),
                Ok(real) => self.put_file(src, dst, &real),
                Err(_) => {
                    self.ctx.begin(&shown, Some(&target), 0);
                    self.ctx.fail(&shown, t!("odkaz nikam nevede", "the link points nowhere"));
                    self.ctx.finish();
                    Ok(false)
                }
            };
        }
        self.ctx.begin(&shown, Some(&target), 0);
        let link = step!(self.ctx.attempt(&shown, t!("Nelze přečíst odkaz", "Cannot read link"), |_| src.read_link()));
        let mut dst = dst.clone();
        let write = self.resolve(src, &mut dst, info)?;
        if write == Put::Skip {
            self.ctx.finish();
            return Ok(false);
        }
        let shown_dst = dst.shown();
        step!(self.ctx.attempt(&shown_dst, t!("Nelze vytvořit odkaz", "Cannot create link"), |_| {
            if write == Put::Replace {
                dst.remove_file()?;
            }
            dst.symlink(&link)
        }));
        self.ctx.finish();
        if self.mode == Mode::Move {
            step!(
                self.ctx
                    .attempt(&shown, t!("Nelze odstranit zdroj", "Cannot remove the source"), |_| src.remove_file())
            );
        }
        Ok(true)
    }

    fn put_file(&mut self, src: &Place, dst: &Place, info: &Info) -> Result<bool, Cancelled> {
        let shown = src.shown();
        self.ctx.begin(&shown, Some(&dst.shown()), info.size);
        let mut dst = dst.clone();
        let write = self.resolve(src, &mut dst, info)?;
        if write == Put::Skip {
            self.ctx.finish();
            return Ok(false);
        }
        let shown_dst = dst.shown();
        self.ctx.retarget(&shown_dst);
        step!(self.ctx.attempt(&shown_dst, t!("Nelze zkopírovat", "Cannot copy"), |ctx| {
            ctx.rewind();
            match write {
                Put::Append => copy(ctx, src, &dst, true),
                Put::Replace => {
                    let tmp = dst.sibling(&temp_name(&dst));
                    copy(ctx, src, &tmp, false).and_then(|()| {
                        tmp.set_attributes(info);
                        tmp.replace(&dst).inspect_err(|_| {
                            let _ = tmp.remove_file();
                        })
                    })
                }
                Put::New | Put::Skip => copy(ctx, src, &dst, false).map(|()| dst.set_attributes(info)),
            }
        }));
        self.ctx.finish();
        if self.mode == Mode::Move {
            step!(
                self.ctx
                    .attempt(&shown, t!("Nelze odstranit zdroj", "Cannot remove the source"), |_| src.remove_file())
            );
        }
        Ok(true)
    }

    /// What to do when `dst` exists; may change it (a free name).
    fn resolve(&mut self, src: &Place, dst: &mut Place, info: &Info) -> Result<Put, Cancelled> {
        loop {
            let Ok(dst_info) = dst.lstat() else { return Ok(Put::New) };
            if dst_info.kind == Kind::Dir {
                self.ctx.fail(
                    &dst.shown(),
                    t!("v cíli je adresář stejného jména", "a folder with the same name exists in the target"),
                );
                return Ok(Put::Skip);
            }
            let can_append = info.kind == Kind::File && dst_info.kind == Kind::File;
            let resolution = match self.existing {
                Existing::Ask => {
                    let conflict = Conflict {
                        source: src.shown(),
                        target: dst.shown(),
                        source_size: info.size,
                        source_modified: info.modified,
                        target_size: dst_info.size,
                        target_modified: dst_info.modified,
                        can_append,
                    };
                    let Answer { resolution, for_all } = self.ctx.conflict(&conflict);
                    if for_all {
                        self.existing = match resolution {
                            Resolution::Overwrite => Existing::Overwrite,
                            Resolution::Skip => Existing::Skip,
                            Resolution::OverwriteOlder => Existing::OverwriteOlder,
                            Resolution::Append => Existing::Append,
                            Resolution::Rename(_) => Existing::Rename,
                            Resolution::Cancel => Existing::Ask,
                        };
                    }
                    resolution
                }
                Existing::Overwrite => Resolution::Overwrite,
                Existing::Skip => Resolution::Skip,
                Existing::OverwriteOlder => Resolution::OverwriteOlder,
                Existing::Append => Resolution::Append,
                Existing::Rename => Resolution::Rename(dst.sibling(&free_name(dst)).shown()),
            };
            let newer = matches!((info.modified, dst_info.modified), (Some(s), Some(t)) if s > t);
            return Ok(match resolution {
                Resolution::Overwrite => Put::Replace,
                Resolution::OverwriteOlder if newer => Put::Replace,
                Resolution::Append if can_append => Put::Append,
                Resolution::Skip | Resolution::OverwriteOlder | Resolution::Append => Put::Skip,
                Resolution::Rename(name) => {
                    let name = name.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
                    *dst = dst.sibling(&name);
                    continue;
                }
                Resolution::Cancel => {
                    self.ctx.cancel();
                    return Err(Cancelled);
                }
            });
        }
    }
}

/// Streams the content of `src` into `dst` (new, or appended to).
/// A failed new file is removed.
fn copy(ctx: &mut Ctx<'_>, src: &Place, dst: &Place, append: bool) -> io::Result<()> {
    let mut reader = src.reader()?;
    let mut writer = dst.writer(append)?;
    let result = (|| {
        let mut buf = vec![0; BUF];
        loop {
            if !ctx.proceed() {
                return Err(interrupted());
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            };
            writer.write_all(&buf[..n])?;
            ctx.add_bytes(n as u64);
        }
        writer.flush()
    })();
    drop(writer);
    if result.is_err() && !append {
        let _ = dst.remove_file();
    }
    result
}

/// `name (n).ext`, free in the same directory.
fn free_name(place: &Place) -> String {
    let name = place.name().unwrap_or_default();
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name.as_str(), ""),
    };
    (2..u32::MAX)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|candidate| !place.sibling(candidate).exists())
        .unwrap_or(name)
}

/// A hidden name for content that will replace `place`.
fn temp_name(place: &Place) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = place.name().unwrap_or_default();
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = format!(".{name}.nearmc-{}-{n}", std::process::id());
        if !place.sibling(&candidate).exists() {
            return candidate;
        }
    }
}
