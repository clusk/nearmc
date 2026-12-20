//! Copying and moving.
//!
//! A move renames where it can (the same file system, a free target) and
//! otherwise copies and then deletes, file by file. Directories that exist
//! on both sides are merged; conflicts are decided per file.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use nearmc_core::t;

use super::{
    Answer, Cancelled, Conflict, Control, Ctx, Report, Resolution, Stop, TreeSize, Ui, data, meta, misc, step,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Copy,
    Move,
}

/// What to do with targets that already exist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Existing {
    #[default]
    Ask,
    Overwrite,
    Skip,
    /// Overwrite only when the source is newer.
    OverwriteOlder,
    Append,
    /// Copy under a free name (`name (2).ext`).
    Rename,
}

#[derive(Clone, Copy, Debug)]
pub struct TransferOptions {
    pub mode: Mode,
    pub existing: Existing,
    /// Keep permissions, owner (where allowed), times and extended
    /// attributes. A move always keeps them.
    pub preserve: bool,
    /// Copy what symbolic links point to instead of the links.
    pub follow_links: bool,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self { mode: Mode::Copy, existing: Existing::Ask, preserve: true, follow_links: false }
    }
}

/// Copies or moves `sources` to `target`.
///
/// With `into` (the user wrote a trailing slash), or with several sources,
/// `target` is a directory and is created when missing. Otherwise an
/// existing directory is entered too, and anything else is the new name of
/// the single source.
pub fn transfer(
    sources: &[PathBuf],
    target: &Path,
    into: bool,
    options: TransferOptions,
    control: &Control,
    ui: &mut dyn Ui,
) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let into = into || sources.len() > 1;
    if into
        && !target.is_dir()
        && ctx
            .attempt(target, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| fs::create_dir_all(target))
            .is_err()
    {
        return ctx.into_report(0);
    }
    let into = into || target.is_dir();
    let mut done = 0;
    let mut pending = Vec::new();
    for source in sources {
        let dest = match (into, source.file_name()) {
            (true, Some(name)) => target.join(name),
            (true, None) => {
                ctx.fail(source, t!("neplatný název zdroje", "invalid source name"));
                continue;
            }
            (false, _) => target.to_path_buf(),
        };
        match precheck(source, &dest, options.follow_links && options.mode == Mode::Copy) {
            Ok(()) => pending.push((source.clone(), dest)),
            Err(reason) => ctx.fail(source, reason),
        }
    }
    // Moves within one file system are renames: no need to measure them.
    if options.mode == Mode::Move {
        pending.retain(|(source, dest)| {
            let renamed = fs::symlink_metadata(dest).is_err() && misc::rename_noreplace(source, dest).is_ok();
            done += usize::from(renamed);
            !renamed
        });
    }
    let mut total = TreeSize::default();
    for (source, _) in &pending {
        total += misc::measure(source, control);
    }
    ctx.progress.total_items = total.items();
    ctx.progress.total_bytes = total.bytes;
    let mut job = Transfer {
        ctx,
        mode: options.mode,
        preserve: options.preserve || options.mode == Mode::Move,
        follow: options.follow_links && options.mode == Mode::Copy,
        existing: options.existing,
        links: HashMap::new(),
        stack: Vec::new(),
    };
    for (source, dest) in &pending {
        match job.put(source, dest) {
            Ok(complete) => done += usize::from(complete),
            Err(Cancelled) => break,
        }
    }
    job.ctx.into_report(done)
}

/// Refuses copying something onto itself or a directory into itself.
fn precheck(source: &Path, dest: &Path, follow: bool) -> Result<(), String> {
    let Ok(meta) = fs::symlink_metadata(source) else {
        return Err(t!("zdroj neexistuje", "the source does not exist").to_string());
    };
    // Where the entry itself is (its parent resolved), not where a link points.
    let place = |path: &Path| -> Option<PathBuf> {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Some(fs::canonicalize(parent).ok()?.join(path.file_name()?))
    };
    let (Some(from), Some(to)) = (place(source), place(dest)) else { return Ok(()) };
    if from == to {
        return Err(t!("zdroj a cíl jsou totéž", "source and target are the same").to_string());
    }
    let is_dir = meta.is_dir() || (follow && meta.file_type().is_symlink() && source.is_dir());
    if is_dir {
        let real = fs::canonicalize(source).unwrap_or(from);
        if to.starts_with(&real) {
            return Err(t!("adresář nelze kopírovat do sebe sama", "cannot copy a folder into itself").to_string());
        }
    }
    Ok(())
}

/// How the content of a file gets to its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Write {
    New,
    Replace,
    Append,
    Skip,
}

struct Transfer<'a> {
    ctx: Ctx<'a>,
    mode: Mode,
    preserve: bool,
    follow: bool,
    /// The policy for conflicts; "for all" answers change it.
    existing: Existing,
    /// Hard-linked files already copied: (device, inode) → their copy.
    links: HashMap<(u64, u64), PathBuf>,
    /// Directories being copied, to notice symlink loops.
    stack: Vec<(u64, u64)>,
}

impl Transfer<'_> {
    /// Copies or moves one entry. `Ok(true)` when everything of it arrived
    /// (and, for a move, left the source).
    fn put(&mut self, src: &Path, dst: &Path) -> Result<bool, Cancelled> {
        let meta = match self.ctx.attempt(src, t!("Nelze načíst", "Cannot read"), |_| fs::symlink_metadata(src)) {
            Ok(meta) => meta,
            Err(Stop::Cancel) => return Err(Cancelled),
            Err(_) => {
                self.ctx.begin(src, Some(dst), 0);
                self.ctx.finish();
                return Ok(false);
            }
        };
        if self.mode == Mode::Move
            && let Some(complete) = self.rename(src, dst, &meta)?
        {
            return Ok(complete);
        }
        let meta = if self.follow && meta.file_type().is_symlink() { fs::metadata(src).unwrap_or(meta) } else { meta };
        let kind = meta.file_type();
        if kind.is_dir() {
            return self.put_dir(src, dst, &meta);
        }
        self.ctx.begin(src, Some(dst), if kind.is_file() { meta.len() } else { 0 });
        let result = if kind.is_symlink() {
            self.put_link(src, dst, &meta)
        } else if kind.is_file() {
            self.put_file(src, dst, &meta)
        } else {
            self.ctx.fail(
                src,
                t!(
                    "speciální soubor (zařízení, roura, socket) se nekopíruje",
                    "special files (devices, pipes, sockets) are not copied"
                ),
            );
            Ok(false)
        };
        self.ctx.finish();
        result
    }

    /// A move by renaming, when the target is free and on the same file
    /// system. `None`: it has to be copied (or merged).
    fn rename(&mut self, src: &Path, dst: &Path, meta: &Metadata) -> Result<Option<bool>, Cancelled> {
        if let Ok(dst_meta) = fs::symlink_metadata(dst) {
            // Only the letter case changes on a case-insensitive disk.
            let case_only = src != dst
                && same_file(src, meta, dst, &dst_meta)
                && src.to_string_lossy().to_lowercase() == dst.to_string_lossy().to_lowercase();
            if !case_only {
                return Ok(None);
            }
            return match self.ctx.attempt(src, t!("Nelze přejmenovat", "Cannot rename"), |_| fs::rename(src, dst)) {
                Ok(()) => {
                    self.ctx.account(misc::measure(dst, self.ctx.control()));
                    Ok(Some(true))
                }
                Err(Stop::Cancel) => Err(Cancelled),
                Err(_) => {
                    self.ctx.account(misc::measure(src, self.ctx.control()));
                    Ok(Some(false))
                }
            };
        }
        let renamed =
            self.ctx.attempt(src, t!("Nelze přesunout", "Cannot move"), |_| match misc::rename_noreplace(src, dst) {
                Ok(()) => Ok(true),
                Err(err) if matches!(err.kind(), io::ErrorKind::CrossesDevices | io::ErrorKind::AlreadyExists) => {
                    Ok(false)
                }
                Err(err) => Err(err),
            });
        match renamed {
            Ok(true) => {
                self.ctx.account(misc::measure(dst, self.ctx.control()));
                Ok(Some(true))
            }
            Ok(false) => Ok(None),
            Err(Stop::Cancel) => Err(Cancelled),
            Err(_) => {
                self.ctx.account(misc::measure(src, self.ctx.control()));
                Ok(Some(false))
            }
        }
    }

    fn put_dir(&mut self, src: &Path, dst: &Path, meta: &Metadata) -> Result<bool, Cancelled> {
        self.ctx.begin(src, Some(dst), 0);
        let id = file_id(meta);
        if id.is_some_and(|id| self.stack.contains(&id)) {
            self.ctx.fail(src, t!("odkaz vede do sebe sama (smyčka)", "the link points to itself (loop)"));
            self.ctx.finish();
            return Ok(false);
        }
        let created =
            match self.ctx.attempt(dst, t!("Nelze vytvořit adresář", "Cannot create folder"), |_| make_dir(dst)) {
                Ok(created) => created,
                Err(Stop::Cancel) => return Err(Cancelled),
                Err(_) => return Ok(self.skip_tree(src)),
            };
        self.ctx.finish();
        let names = match self.ctx.attempt(src, t!("Nelze číst adresář", "Cannot read folder"), |_| list(src)) {
            Ok(names) => names,
            Err(Stop::Cancel) => return Err(Cancelled),
            Err(_) => return Ok(self.skip_tree(src)),
        };
        if let Some(id) = id {
            self.stack.push(id);
        }
        let mut complete = true;
        for name in names {
            complete &= self.put(&src.join(&name), &dst.join(&name))?;
        }
        if id.is_some() {
            self.stack.pop();
        }
        // Permissions last, so a read-only directory could still be filled.
        if created && self.preserve {
            meta::apply(src, dst, meta, false);
        }
        if self.mode == Mode::Move && complete {
            // Skipped children stay in the source, and so does the directory.
            step!(self.ctx.attempt(
                src,
                t!("Nelze odstranit zdrojový adresář", "Cannot remove the source folder"),
                |_| fs::remove_dir(src)
            ));
        }
        Ok(complete)
    }

    /// Counts the rest of a directory that is skipped as done.
    fn skip_tree(&mut self, src: &Path) -> bool {
        let mut size = misc::measure(src, self.ctx.control());
        size.dirs = size.dirs.saturating_sub(1);
        self.ctx.finish();
        self.ctx.account(size);
        false
    }

    fn put_link(&mut self, src: &Path, dst: &Path, meta: &Metadata) -> Result<bool, Cancelled> {
        let target =
            step!(self.ctx.attempt(src, t!("Nelze přečíst odkaz", "Cannot read link"), |_| fs::read_link(src)));
        let mut dst = dst.to_path_buf();
        let write = self.resolve(src, &mut dst, meta)?;
        if write == Write::Skip {
            return Ok(false);
        }
        self.ctx.retarget(&dst);
        let dir = link_to_dir(src, meta);
        step!(self.ctx.attempt(&dst, t!("Nelze vytvořit odkaz", "Cannot create link"), |_| {
            if write == Write::Replace {
                // Made aside and renamed over: the old entry stays until then.
                let tmp = misc::temp_name(&dst);
                misc::symlink(&target, &tmp, dir)?;
                fs::rename(&tmp, &dst).inspect_err(|_| {
                    let _ = fs::remove_file(&tmp);
                })
            } else {
                misc::symlink(&target, &dst, dir)
            }
        }));
        if self.preserve {
            meta::apply(src, &dst, meta, true);
        }
        if self.mode == Mode::Move {
            step!(
                self.ctx
                    .attempt(src, t!("Nelze odstranit zdroj", "Cannot remove the source"), |_| fs::remove_file(src))
            );
        }
        Ok(true)
    }

    fn put_file(&mut self, src: &Path, dst: &Path, meta: &Metadata) -> Result<bool, Cancelled> {
        let mut dst = dst.to_path_buf();
        let write = self.resolve(src, &mut dst, meta)?;
        if write == Write::Skip {
            return Ok(false);
        }
        self.ctx.retarget(&dst);
        // A move over an existing file on the same file system: one rename.
        if self.mode == Mode::Move && write == Write::Replace && fs::rename(src, &dst).is_ok() {
            return Ok(true);
        }
        // Another name of a file copied already becomes a hard link again.
        let id = if self.mode == Mode::Copy && nlink(meta) > 1 { file_id(meta) } else { None };
        if let Some(first) = id.and_then(|id| self.links.get(&id)).cloned()
            && write != Write::Append
        {
            let linked = if write == Write::Replace {
                let tmp = misc::temp_name(&dst);
                fs::hard_link(&first, &tmp).and_then(|()| {
                    fs::rename(&tmp, &dst).inspect_err(|_| {
                        let _ = fs::remove_file(&tmp);
                    })
                })
            } else {
                fs::hard_link(&first, &dst)
            };
            if linked.is_ok() {
                return Ok(true);
            }
        }
        let (preserve, sync) = (self.preserve, self.mode == Mode::Move);
        step!(self.ctx.attempt(&dst, t!("Nelze zkopírovat", "Cannot copy"), |ctx| {
            ctx.rewind();
            match write {
                Write::Append => data::append(ctx, src, &dst, sync),
                Write::Replace => {
                    let tmp = misc::temp_name(&dst);
                    data::copy_new(ctx, src, &tmp, preserve, sync).and_then(|()| {
                        fs::rename(&tmp, &dst).inspect_err(|_| {
                            let _ = fs::remove_file(&tmp);
                        })
                    })
                }
                Write::New | Write::Skip => data::copy_new(ctx, src, &dst, preserve, sync),
            }
        }));
        if let Some(id) = id {
            self.links.insert(id, dst);
        }
        if self.mode == Mode::Move {
            step!(
                self.ctx
                    .attempt(src, t!("Nelze odstranit zdroj", "Cannot remove the source"), |_| fs::remove_file(src))
            );
        }
        Ok(true)
    }

    /// Decides what happens when `dst` exists; may change `dst` (rename).
    fn resolve(&mut self, src: &Path, dst: &mut PathBuf, meta: &Metadata) -> Result<Write, Cancelled> {
        loop {
            let Ok(dst_meta) = fs::symlink_metadata(&*dst) else { return Ok(Write::New) };
            if same_file(src, meta, dst, &dst_meta) {
                self.ctx.fail(src, t!("zdroj a cíl jsou tentýž soubor", "source and target are the same file"));
                return Ok(Write::Skip);
            }
            if dst_meta.is_dir() {
                self.ctx.fail(
                    dst,
                    t!("v cíli je adresář stejného jména", "a folder with the same name exists in the target"),
                );
                return Ok(Write::Skip);
            }
            let can_append = meta.is_file() && dst_meta.is_file();
            let resolution = match self.existing {
                Existing::Ask => {
                    let conflict = Conflict {
                        source: src.to_path_buf(),
                        target: dst.clone(),
                        source_size: meta.len(),
                        source_modified: meta.modified().ok(),
                        target_size: dst_meta.len(),
                        target_modified: dst_meta.modified().ok(),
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
                Existing::Rename => Resolution::Rename(misc::unique_name(dst)),
            };
            return Ok(match resolution {
                Resolution::Overwrite => Write::Replace,
                Resolution::OverwriteOlder if newer(meta, &dst_meta) => Write::Replace,
                Resolution::Append if can_append => Write::Append,
                // Not newer, or nothing to append to: leave it be.
                Resolution::Skip | Resolution::OverwriteOlder | Resolution::Append => Write::Skip,
                Resolution::Rename(name) => {
                    *dst = name;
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

/// Creates the directory, or accepts an existing one (a merge). True when
/// it was created.
fn make_dir(dst: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(dst) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => fs::create_dir(dst).map(|()| true),
        Err(err) => Err(err),
        Ok(meta) if meta.is_dir() || (meta.file_type().is_symlink() && dst.is_dir()) => Ok(false),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            t!("v cíli je soubor stejného jména", "a file with the same name exists in the target"),
        )),
    }
}

/// Names in a directory, sorted (a stable, predictable order).
pub(crate) fn list(dir: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(dir)?.map(|entry| entry.map(|e| e.file_name())).collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

fn newer(source: &Metadata, target: &Metadata) -> bool {
    matches!((source.modified(), target.modified()), (Ok(s), Ok(t)) if s > t)
}

#[cfg(unix)]
#[allow(clippy::unnecessary_wraps, reason = "unknown on other platforms")]
fn file_id(meta: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
const fn file_id(_: &Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn nlink(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.nlink()
}

#[cfg(not(unix))]
const fn nlink(_: &Metadata) -> u64 {
    1
}

/// Both paths name the same file (hard links, case-insensitive names…).
fn same_file(a: &Path, a_meta: &Metadata, b: &Path, b_meta: &Metadata) -> bool {
    #[cfg(unix)]
    {
        let _ = (a, b);
        file_id(a_meta) == file_id(b_meta)
    }
    #[cfg(not(unix))]
    {
        let _ = (a_meta, b_meta);
        match (fs::canonicalize(a), fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a.as_os_str().eq_ignore_ascii_case(b.as_os_str()),
            _ => false,
        }
    }
}

/// The link points to a directory (Windows makes such links differently).
fn link_to_dir(src: &Path, meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        let _ = src;
        meta.file_type().is_symlink_dir()
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        src.is_dir()
    }
}
