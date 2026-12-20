//! Smaller operations: sizes, new directories, links, permissions, and
//! helpers for names.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nearmc_core::t;

use super::transfer::list;
use super::{Cancelled, Control, Ctx, Report, Stop, TreeSize, Ui, describe, step};

/// Counts `path` and everything under it, without following symbolic links
/// (a link counts as a file of its own size 0).
#[must_use]
pub fn measure(path: &Path, control: &Control) -> TreeSize {
    let mut size = TreeSize::default();
    walk(path, control, &mut |_, meta| {
        if meta.is_dir() {
            size.dirs += 1;
        } else {
            size.files += 1;
            if meta.is_file() {
                size.bytes += meta.len();
            }
        }
    });
    size
}

/// Visits `path` and everything under it (parents first).
fn walk(path: &Path, control: &Control, visit: &mut dyn FnMut(&Path, &fs::Metadata)) {
    if control.is_cancelled() {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else { return };
    visit(path, &meta);
    if meta.is_dir()
        && let Ok(read) = fs::read_dir(path)
    {
        for entry in read.flatten() {
            walk(&entry.path(), control, visit);
        }
    }
}

/// Measures every path (F3 on directories). The result is in
/// [`Report::sizes`]; unreadable subdirectories are left out quietly.
pub fn sizes(paths: &[PathBuf], control: &Control, ui: &mut dyn Ui) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let mut sizes = Vec::new();
    for path in paths {
        let mut size = TreeSize::default();
        walk(path, control, &mut |item, meta| {
            if meta.is_dir() {
                size.dirs += 1;
                ctx.begin(item, None, 0);
            } else {
                size.files += 1;
                ctx.progress.done_items += 1;
                if meta.is_file() {
                    size.bytes += meta.len();
                    ctx.progress.done_bytes += meta.len();
                }
            }
        });
        if ctx.cancelled() {
            break;
        }
        sizes.push((path.clone(), size));
    }
    let done = sizes.len();
    let mut report = ctx.into_report(done);
    report.sizes = sizes;
    report
}

/// Compares the contents of file pairs byte by byte; the first file of
/// each pair that differs (or could not be read) ends up in
/// [`Report::different`].
pub fn compare(pairs: &[(PathBuf, PathBuf)], control: &Control, ui: &mut dyn Ui) -> Report {
    const CHUNK: usize = 1 << 20;
    let mut ctx = Ctx::new(control, ui);
    ctx.progress.total_items = pairs.len() as u64;
    ctx.progress.total_bytes = pairs.iter().filter_map(|(a, _)| fs::metadata(a).ok()).map(|m| m.len()).sum();
    let mut different = Vec::new();
    let (mut a_buf, mut b_buf) = (vec![0; CHUNK], vec![0; CHUNK]);
    let mut done = 0;
    for (a, b) in pairs {
        if !ctx.proceed() {
            break;
        }
        let size = fs::metadata(a).map_or(0, |m| m.len());
        ctx.begin(a, Some(b), size);
        let same = (|| -> io::Result<Option<bool>> {
            let (mut fa, mut fb) = (fs::File::open(a)?, fs::File::open(b)?);
            if fa.metadata()?.len() != fb.metadata()?.len() {
                return Ok(Some(false));
            }
            loop {
                if !ctx.proceed() {
                    return Ok(None);
                }
                let n = read_full(&mut fa, &mut a_buf)?;
                let m = read_full(&mut fb, &mut b_buf)?;
                if n != m || a_buf[..n] != b_buf[..m] {
                    return Ok(Some(false));
                }
                if n == 0 {
                    return Ok(Some(true));
                }
                ctx.add_bytes(n as u64);
            }
        })();
        match same {
            Ok(Some(true)) => {}
            Ok(Some(false)) => different.push(a.clone()),
            Ok(None) => break,
            Err(err) => {
                ctx.fail(a, describe(&err));
                different.push(a.clone());
            }
        }
        ctx.finish();
        done += 1;
    }
    let mut report = ctx.into_report(done);
    report.different = different;
    report
}

/// Reads until `buf` is full or the file ends.
fn read_full(file: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    use std::io::Read;
    let mut got = 0;
    while got < buf.len() {
        match file.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(got)
}

/// Creates a directory, including missing parents (`a/b/c`).
///
/// # Errors
/// When it already exists or cannot be created.
pub fn mkdir(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, t!("už existuje", "already exists")));
    }
    fs::create_dir_all(path)
}

/// What kind of link [`link`] makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// A symbolic link with the absolute path of the source.
    Symbolic,
    /// A symbolic link with a path relative to the link's directory.
    Relative,
    /// Another name of the same file (not for directories).
    Hard,
}

/// Makes a link to every source: in `target` when it is a directory (or
/// `into` / several sources), otherwise named `target`.
pub fn link(
    sources: &[PathBuf],
    target: &Path,
    into: bool,
    kind: LinkKind,
    control: &Control,
    ui: &mut dyn Ui,
) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let into = into || sources.len() > 1 || target.is_dir();
    ctx.progress.total_items = sources.len() as u64;
    let mut done = 0;
    for source in sources {
        let dest = match (into, source.file_name()) {
            (true, Some(name)) => target.join(name),
            (true, None) => continue,
            (false, _) => target.to_path_buf(),
        };
        ctx.begin(source, Some(&dest), 0);
        let made =
            ctx.attempt(&dest, t!("Nelze vytvořit odkaz", "Cannot create link"), |_| make_link(source, &dest, kind));
        ctx.finish();
        match made {
            Ok(()) => done += 1,
            Err(Stop::Cancel) => break,
            Err(_) => {}
        }
    }
    ctx.into_report(done)
}

fn make_link(source: &Path, dest: &Path, kind: LinkKind) -> io::Result<()> {
    let dir = source.is_dir();
    match kind {
        LinkKind::Hard if fs::symlink_metadata(source)?.is_dir() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            t!("pevný odkaz na adresář vytvořit nejde", "cannot create a hard link to a folder"),
        )),
        LinkKind::Hard => fs::hard_link(source, dest),
        LinkKind::Symbolic => symlink(source, dest, dir),
        LinkKind::Relative => {
            let base = dest.parent().unwrap_or(Path::new(""));
            symlink(&relative_path(base, source), dest, dir)
        }
    }
}

/// Creates a symbolic link `link` → `target` (`dir`: it points to a
/// directory, which Windows needs to know).
pub(crate) fn symlink(target: &Path, link: &Path, dir: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        let _ = dir;
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        if dir {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link, dir);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            t!("symbolické odkazy tu nejsou", "symbolic links are not supported here"),
        ))
    }
}

/// The path of `target` relative to the directory `base` (both absolute and
/// normalized), e.g. `../lib/x` from `/a/bin` to `/a/lib/x`.
#[must_use]
pub fn relative_path(base: &Path, target: &Path) -> PathBuf {
    let base: Vec<Component<'_>> = base.components().collect();
    let target: Vec<Component<'_>> = target.components().collect();
    let common = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    // Different roots (other drives on Windows): only an absolute path works.
    if common == 0 {
        return target.iter().collect();
    }
    let mut out: PathBuf = base[common..].iter().map(|_| Component::ParentDir).collect();
    out.extend(&target[common..]);
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Changes permission bits of `paths`: `set` bits are added, `clear` bits
/// removed, the rest stays. With `recursive` also everything inside
/// directories. Symbolic links are left alone (chmod would follow them).
/// Outside Unix only the write bits mean something: read-only or not.
pub fn chmod(paths: &[PathBuf], set: u32, clear: u32, recursive: bool, control: &Control, ui: &mut dyn Ui) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let mut total = TreeSize::default();
    for path in paths {
        total += if recursive { measure(path, control) } else { TreeSize { files: 1, ..TreeSize::default() } };
    }
    ctx.progress.total_items = total.items();
    let mut done = 0;
    for path in paths {
        match change_mode(&mut ctx, path, set, clear, recursive) {
            Ok(complete) => done += usize::from(complete),
            Err(Cancelled) => break,
        }
    }
    ctx.into_report(done)
}

fn change_mode(ctx: &mut Ctx<'_>, path: &Path, set: u32, clear: u32, recursive: bool) -> Result<bool, Cancelled> {
    ctx.begin(path, None, 0);
    let meta = match ctx.attempt(path, t!("Nelze načíst", "Cannot read"), |_| fs::symlink_metadata(path)) {
        Ok(meta) => meta,
        Err(Stop::Cancel) => return Err(Cancelled),
        Err(_) => {
            ctx.finish();
            return Ok(false);
        }
    };
    if meta.file_type().is_symlink() {
        ctx.finish();
        return Ok(true);
    }
    let old = mode_of(&meta);
    let descend = recursive && meta.is_dir();
    // Added bits first, so the directory can be entered; removed bits after
    // its content is done.
    let mut complete = true;
    let mut current = old;
    if descend {
        let opened = old | set;
        if opened != old {
            complete &= set_mode(ctx, path, opened)?;
            current = opened;
        }
        ctx.finish();
        let names = step!(ctx.attempt(path, t!("Nelze číst adresář", "Cannot read folder"), |_| list(path)));
        for name in names {
            complete &= change_mode(ctx, &path.join(name), set, clear, recursive)?;
        }
    }
    let new = (old | set) & !clear;
    if new != current {
        complete &= set_mode(ctx, path, new)?;
    }
    if !descend {
        ctx.finish();
    }
    Ok(complete)
}

fn set_mode(ctx: &mut Ctx<'_>, path: &Path, mode: u32) -> Result<bool, Cancelled> {
    step!(ctx.attempt(path, t!("Nelze změnit práva", "Cannot change permissions"), |_| fs::set_permissions(
        path,
        permissions_of(path, mode)?
    )));
    Ok(true)
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn mode_of(meta: &fs::Metadata) -> u32 {
    if meta.permissions().readonly() { 0o555 } else { 0o777 }
}

#[cfg(unix)]
#[allow(clippy::unnecessary_wraps, reason = "fallible on other platforms")]
fn permissions_of(_: &Path, mode: u32) -> io::Result<fs::Permissions> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn permissions_of(path: &Path, mode: u32) -> io::Result<fs::Permissions> {
    let mut permissions = fs::symlink_metadata(path)?.permissions();
    #[allow(clippy::permissions_set_readonly_false, reason = "the user asked to make it writable")]
    permissions.set_readonly(mode & 0o222 == 0);
    Ok(permissions)
}

/// A free name next to `path`: `name (2).ext`, `name (3).ext`…
#[must_use]
pub fn unique_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().map_or_default(|s| s.to_string_lossy().into_owned());
    let ext = path.extension().map_or_default(|e| format!(".{}", e.to_string_lossy()));
    (2..u32::MAX)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|candidate| fs::symlink_metadata(candidate).is_err())
        .unwrap_or_else(|| path.to_path_buf())
}

/// A hidden temporary name next to `path`, for content that replaces it.
pub(crate) fn temp_name(path: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = path.with_file_name(format!(".{name}.nearmc-{}-{n}", std::process::id()));
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
}

/// Renames without ever replacing an existing `to` (an atomic check where
/// the system has one: `RENAME_NOREPLACE`, `RENAME_EXCL`).
pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            // This file system cannot: check, then rename.
            Err(err) if [Errno::INVAL, Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&err) => {}
            Err(err) => return Err(err.into()),
        }
    }
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, t!("cíl už existuje", "the target already exists")));
    }
    fs::rename(from, to)
}
