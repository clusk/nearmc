//! Copying file content. Clones where the file system can (reflink on
//! Linux, clonefile on macOS), keeps the holes of sparse files, and reports
//! progress and honours pause/cancel after every chunk.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

use nearmc_core::t;

use super::{Ctx, meta};

/// Plain reads and writes go in pieces of this size.
const BUF: usize = 1 << 20;
/// Kernel-side copies (`copy_file_range`) go in pieces of this size.
#[cfg(target_os = "linux")]
const CHUNK: usize = 4 << 20;

/// The error a cancelled copy ends with.
pub(crate) fn interrupted() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, t!("přerušeno", "interrupted"))
}

/// Copies `src` into the new file `dst`, which must not exist, and gives it
/// the attributes of `src` when `preserve` (as they are now: a retry after
/// the user fixed something sees the fix). With `sync` the data is on disk
/// before this returns (a move deletes the source next). A failed copy
/// leaves no `dst` behind.
pub(crate) fn copy_new(ctx: &mut Ctx<'_>, src: &Path, dst: &Path, preserve: bool, sync: bool) -> io::Result<()> {
    let source = File::open(src)?;
    let meta = source.metadata()?;
    let len = meta.len();
    #[cfg(target_vendor = "apple")]
    if rustix::fs::fclonefileat(&source, rustix::fs::CWD, dst, rustix::fs::CloneFlags::empty()).is_ok() {
        ctx.add_bytes(len);
        if preserve {
            meta::apply(src, dst, &meta, false);
        } else {
            meta::touch(dst);
        }
        return Ok(());
    }
    let target = create(dst, &meta, preserve)?;
    let result = fill(ctx, &source, &target, len).and_then(|()| if sync { target.sync_all() } else { Ok(()) });
    drop(target);
    match result {
        Ok(()) => {
            if preserve {
                meta::apply(src, dst, &meta, false);
            }
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_file(dst);
            Err(err)
        }
    }
}

/// Appends the content of `src` to the existing file `dst`.
pub(crate) fn append(ctx: &mut Ctx<'_>, src: &Path, dst: &Path, sync: bool) -> io::Result<()> {
    let mut source = File::open(src)?;
    let mut target = OpenOptions::new().append(true).open(dst)?;
    stream(ctx, &mut source, &mut target)?;
    if sync { target.sync_all() } else { Ok(()) }
}

/// Creates the target file. While it is being filled only the owner can
/// read it when the exact permissions come at the end; otherwise it gets the
/// source's permissions as the umask allows (like `cp` without `-p`).
fn create(dst: &Path, meta: &Metadata, preserve: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(if preserve { 0o600 } else { meta.permissions().mode() & 0o777 });
    }
    #[cfg(not(unix))]
    let _ = (meta, preserve);
    options.open(dst)
}

#[cfg(unix)]
fn fill(ctx: &mut Ctx<'_>, source: &File, target: &File, len: u64) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if rustix::fs::ioctl_ficlone(target, source).is_ok() {
        ctx.add_bytes(len);
        return Ok(());
    }
    sparse(ctx, source, target, len)
}

#[cfg(not(unix))]
fn fill(ctx: &mut Ctx<'_>, source: &File, target: &File, _len: u64) -> io::Result<()> {
    let (mut source, mut target) = (source, target);
    stream(ctx, &mut source, &mut target)
}

/// Copies only the data of `source`: holes are skipped and stay holes.
#[cfg(unix)]
fn sparse(ctx: &mut Ctx<'_>, source: &File, target: &File, len: u64) -> io::Result<()> {
    use rustix::fs::{SeekFrom, seek};
    use rustix::io::Errno;
    let mut pos = 0;
    while pos < len {
        let start = match seek(source, SeekFrom::Data(pos)) {
            Ok(start) => start.min(len),
            // Only a hole is left.
            Err(err) if err == Errno::NXIO => len,
            // The file system cannot tell: copy everything.
            Err(_) => {
                range(ctx, source, target, pos, len)?;
                break;
            }
        };
        ctx.add_bytes(start - pos);
        if start >= len {
            break;
        }
        let end = seek(source, SeekFrom::Hole(start)).map_or(len, |hole| hole.min(len));
        range(ctx, source, target, start, end.max(start + 1).min(len))?;
        pos = end.max(start + 1);
    }
    // A trailing hole.
    target.set_len(len)
}

/// Copies bytes `start..end` to the same place in `target`.
#[cfg(unix)]
fn range(ctx: &mut Ctx<'_>, source: &File, target: &File, start: u64, end: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    let mut off_in = start;
    #[cfg(target_os = "linux")]
    {
        use rustix::io::Errno;
        let mut off_out = start;
        while off_in < end {
            let want = usize::try_from(end - off_in).unwrap_or(CHUNK).min(CHUNK);
            match rustix::fs::copy_file_range(source, Some(&mut off_in), target, Some(&mut off_out), want) {
                // Special files report no data: read what is left normally.
                Ok(0) => break,
                Ok(n) => {
                    ctx.add_bytes(n as u64);
                    if !ctx.proceed() {
                        return Err(interrupted());
                    }
                }
                // Not between these file systems: plain reads and writes.
                Err(err)
                    if [Errno::XDEV, Errno::INVAL, Errno::NOSYS, Errno::OPNOTSUPP, Errno::PERM, Errno::BADF]
                        .contains(&err) =>
                {
                    break;
                }
                Err(err) => return Err(err.into()),
            }
        }
    }
    let mut buf = vec![0; BUF.min(usize::try_from(end - off_in).unwrap_or(BUF)).max(1)];
    while off_in < end {
        let want = usize::try_from(end - off_in).unwrap_or(BUF).min(buf.len());
        let n = match source.read_at(&mut buf[..want], off_in) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        target.write_all_at(&buf[..n], off_in)?;
        off_in += n as u64;
        ctx.add_bytes(n as u64);
        if !ctx.proceed() {
            return Err(interrupted());
        }
    }
    Ok(())
}

/// Copies a stream to its end.
fn stream(ctx: &mut Ctx<'_>, source: &mut impl Read, target: &mut impl Write) -> io::Result<()> {
    let mut buf = vec![0; BUF];
    loop {
        let n = match source.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        target.write_all(&buf[..n])?;
        ctx.add_bytes(n as u64);
        if !ctx.proceed() {
            return Err(interrupted());
        }
    }
}

/// Overwrites the content of `path` with zeros and flushes it to disk.
pub(crate) fn zero(ctx: &mut Ctx<'_>, path: &Path, len: u64) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).open(path)?;
    let zeros = vec![0; BUF];
    let mut left = len;
    while left > 0 {
        let n = usize::try_from(left).unwrap_or(BUF).min(BUF);
        file.write_all(&zeros[..n])?;
        left -= n as u64;
        ctx.add_bytes(n as u64);
        if !ctx.proceed() {
            return Err(interrupted());
        }
    }
    file.sync_all()?;
    file.set_len(0)?;
    file.sync_all()
}
