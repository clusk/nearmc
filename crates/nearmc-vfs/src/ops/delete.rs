//! Deleting: to the trash, permanently, or wiped (overwritten first).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use nearmc_core::t;

use super::transfer::list;
use super::{Cancelled, Control, Ctx, Report, Stop, TreeSize, Ui, data, misc, step};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteMode {
    Trash,
    Permanent,
    /// Overwrite file content with zeros, rename, then delete.
    Wipe,
}

/// Deletes `paths`. Symbolic links are removed, never what they point to.
pub fn delete(paths: &[PathBuf], mode: DeleteMode, control: &Control, ui: &mut dyn Ui) -> Report {
    let mut ctx = Ctx::new(control, ui);
    let mut total = TreeSize::default();
    for path in paths {
        total += if mode == DeleteMode::Trash {
            TreeSize { files: 1, ..TreeSize::default() }
        } else {
            misc::measure(path, control)
        };
    }
    ctx.progress.total_items = total.items();
    if mode == DeleteMode::Wipe {
        ctx.progress.total_bytes = total.bytes;
    }
    let mut done = 0;
    for path in paths {
        let result = match mode {
            DeleteMode::Trash => to_trash(&mut ctx, path),
            DeleteMode::Permanent => remove(&mut ctx, path, false),
            DeleteMode::Wipe => remove(&mut ctx, path, true),
        };
        match result {
            Ok(complete) => done += usize::from(complete),
            Err(Cancelled) => break,
        }
    }
    ctx.into_report(done)
}

fn to_trash(ctx: &mut Ctx<'_>, path: &Path) -> Result<bool, Cancelled> {
    ctx.begin(path, None, 0);
    let result = ctx.attempt_or(
        path,
        t!("Nelze přesunout do koše", "Cannot move to trash"),
        Some(t!("Smazat &trvale", "Delete &permanently")),
        |_| trash::delete(path).map_err(io::Error::other),
    );
    match result {
        Ok(()) => {
            ctx.finish();
            Ok(true)
        }
        Err(Stop::Alternative) => {
            // The whole tree now counts, not just its top.
            let size = misc::measure(path, ctx.control());
            ctx.progress.total_items += size.items().saturating_sub(1);
            remove(ctx, path, false)
        }
        Err(Stop::Cancel) => Err(Cancelled),
        Err(Stop::Skip) => {
            ctx.finish();
            Ok(false)
        }
    }
}

/// Deletes one entry and everything in it.
fn remove(ctx: &mut Ctx<'_>, path: &Path, wipe: bool) -> Result<bool, Cancelled> {
    let meta = match ctx.attempt(path, t!("Nelze načíst", "Cannot read"), |_| fs::symlink_metadata(path)) {
        Ok(meta) => meta,
        Err(Stop::Cancel) => return Err(Cancelled),
        Err(_) => {
            ctx.begin(path, None, 0);
            ctx.finish();
            return Ok(false);
        }
    };
    if meta.is_dir() {
        ctx.begin(path, None, 0);
        let names = match ctx.attempt(path, t!("Nelze číst adresář", "Cannot read folder"), |_| list(path)) {
            Ok(names) => names,
            Err(Stop::Cancel) => return Err(Cancelled),
            Err(_) => {
                let mut rest = misc::measure(path, ctx.control());
                rest.dirs = rest.dirs.saturating_sub(1);
                ctx.finish();
                ctx.account(rest);
                return Ok(false);
            }
        };
        let mut complete = true;
        for name in names {
            complete &= remove(ctx, &path.join(name), wipe)?;
        }
        ctx.begin(path, None, 0);
        let removed = if complete {
            ctx.attempt(path, t!("Nelze smazat adresář", "Cannot delete folder"), |_| {
                if wipe { fs::remove_dir(scramble(path)?) } else { fs::remove_dir(path) }
            })
        } else {
            Err(Stop::Skip)
        };
        ctx.finish();
        return match removed {
            Ok(()) => Ok(true),
            Err(Stop::Cancel) => Err(Cancelled),
            Err(_) => Ok(false),
        };
    }
    let wipe = wipe && meta.is_file();
    ctx.begin(path, None, if wipe { meta.len() } else { 0 });
    let result = if wipe { wipe_file(ctx, path, &meta) } else { plain(ctx, path) };
    ctx.finish();
    result
}

fn plain(ctx: &mut Ctx<'_>, path: &Path) -> Result<bool, Cancelled> {
    step!(ctx.attempt(path, t!("Nelze smazat", "Cannot delete"), |_| remove_file(path)));
    Ok(true)
}

fn wipe_file(ctx: &mut Ctx<'_>, path: &Path, meta: &fs::Metadata) -> Result<bool, Cancelled> {
    // Overwriting a file with more names would destroy those too.
    let shared =
        ctx.attempt_or(path, t!("Nepřepíšu", "Not overwriting"), Some(t!("&Jen smazat", "&Delete only")), |_| {
            if links(path) > 1 {
                Err(io::Error::other(t!(
                    "soubor má další pevné odkazy, přepsání by zničilo i je",
                    "the file has other hard links, overwriting would destroy them too"
                )))
            } else {
                Ok(())
            }
        });
    match shared {
        Ok(()) => {}
        Err(Stop::Alternative) => return plain(ctx, path),
        Err(Stop::Cancel) => return Err(Cancelled),
        Err(Stop::Skip) => return Ok(false),
    }
    step!(ctx.attempt(path, t!("Nelze přepsat", "Cannot overwrite"), |ctx| {
        ctx.rewind();
        data::zero(ctx, path, meta.len())?;
        remove_file(&scramble(path)?)
    }));
    Ok(true)
}

#[cfg(unix)]
fn links(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).map_or(1, |m| m.nlink())
}

#[cfg(not(unix))]
const fn links(_: &Path) -> u64 {
    1
}

/// Renames `path` so its name does not survive either. Returns the new path.
fn scramble(path: &Path) -> io::Result<PathBuf> {
    let hidden = misc::temp_name(&path.with_file_name("wipe"));
    fs::rename(path, &hidden)?;
    Ok(hidden)
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        // Windows refuses to delete read-only files.
        #[cfg(windows)]
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            let mut permissions = fs::symlink_metadata(path)?.permissions();
            if !permissions.readonly() {
                return Err(err);
            }
            #[allow(clippy::permissions_set_readonly_false, reason = "it is being deleted")]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
            fs::remove_file(path)
        }
        result => result,
    }
}
