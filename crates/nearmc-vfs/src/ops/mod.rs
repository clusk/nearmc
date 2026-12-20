//! File operations: copy, move, delete, links, permissions and sizes.
//!
//! Every operation runs on a worker thread and talks to the user through
//! [`Ui`]: progress, what to do with a target that already exists, what to
//! do after an error. A [`Control`] lets the user pause or cancel it.
//!
//! Safety rules:
//! - nothing is overwritten unless the user said so;
//! - an overwritten file is replaced only once its new content is complete
//!   (the copy goes to a temporary file first);
//! - a move deletes a source file only after its copy finished and was
//!   flushed to disk, and removes source directories only when empty;
//! - symbolic links are never followed when deleting.

mod data;
mod delete;
mod meta;
mod misc;
pub(crate) mod remote;
mod transfer;

#[cfg(test)]
mod tests;

use std::io;
use std::ops::AddAssign;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use nearmc_core::t;

pub use delete::{DeleteMode, delete};
pub use misc::{LinkKind, chmod, compare, link, measure, mkdir, relative_path, sizes, unique_name};
pub use transfer::{Existing, Mode, TransferOptions, transfer};

/// Lets the UI pause or cancel a running operation.
#[derive(Debug, Default)]
pub struct Control {
    cancel: AtomicBool,
    pause: AtomicBool,
}

impl Control {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause.store(paused, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.pause.load(Ordering::Relaxed)
    }

    /// Waits while paused. False when the operation was cancelled.
    #[must_use]
    pub fn proceed(&self) -> bool {
        while self.is_paused() && !self.is_cancelled() {
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.is_cancelled()
    }
}

/// Progress of a running operation.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// What is being processed now.
    pub current: PathBuf,
    /// Where it goes (copy, move, link).
    pub target: Option<PathBuf>,
    /// Bytes of the current file.
    pub file_done: u64,
    pub file_total: u64,
    pub done_items: u64,
    pub total_items: u64,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

/// What is under a path: files (and links), directories, bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeSize {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
}

impl TreeSize {
    #[must_use]
    pub const fn items(&self) -> u64 {
        self.files + self.dirs
    }
}

impl AddAssign for TreeSize {
    fn add_assign(&mut self, other: Self) {
        self.files += other.files;
        self.dirs += other.dirs;
        self.bytes += other.bytes;
    }
}

/// Outcome of an operation.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Top-level items processed completely.
    pub done: usize,
    /// What went wrong or was skipped after an error, with the reason.
    pub errors: Vec<(PathBuf, String)>,
    pub cancelled: bool,
    /// Measured sizes ([`sizes`]).
    pub sizes: Vec<(PathBuf, TreeSize)>,
    /// The first file of every pair whose contents differ ([`compare`]).
    pub different: Vec<PathBuf>,
}

/// A target that already exists.
#[derive(Clone, Debug)]
pub struct Conflict {
    pub source: PathBuf,
    pub target: PathBuf,
    pub source_size: u64,
    pub source_modified: Option<SystemTime>,
    pub target_size: u64,
    pub target_modified: Option<SystemTime>,
    /// Both are regular files, so appending makes sense.
    pub can_append: bool,
}

/// What to do with an existing target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Overwrite,
    Skip,
    /// Copy under this name instead.
    Rename(PathBuf),
    Append,
    /// Overwrite when the source is newer, otherwise skip.
    OverwriteOlder,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub resolution: Resolution,
    /// Do the same with every further conflict (a rename picks free names).
    pub for_all: bool,
}

/// Something failed; the user decides what next.
#[derive(Clone, Debug)]
pub struct Failure {
    pub path: PathBuf,
    /// What could not be done ("Nelze zapsat").
    pub action: String,
    /// Why (Czech where the reason is known).
    pub message: String,
    /// One more way out besides retry/skip/cancel ("Smazat trvale"),
    /// with `&` before its hot key.
    pub alternative: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorChoice {
    Retry,
    Skip,
    SkipAll,
    /// The [`Failure::alternative`].
    Alternative,
    Cancel,
}

/// How an operation reaches the user. Calls come from the worker thread;
/// `conflict` and `error` block until the user answers.
pub trait Ui {
    fn progress(&mut self, progress: &Progress);
    fn conflict(&mut self, conflict: &Conflict) -> Answer;
    fn error(&mut self, failure: &Failure) -> ErrorChoice;
}

/// Human-readable reason of an I/O error, in Czech where it is known.
#[must_use]
pub fn describe(err: &io::Error) -> String {
    use io::ErrorKind as K;
    // Errors made here carry their own (Czech) text.
    if let Some(inner) = err.get_ref() {
        return inner.to_string();
    }
    let text = match err.kind() {
        K::NotFound => t!("neexistuje", "does not exist"),
        K::PermissionDenied => t!("přístup odepřen", "permission denied"),
        K::AlreadyExists => t!("už existuje", "already exists"),
        K::StorageFull => t!("na disku není místo", "no space left on the disk"),
        K::QuotaExceeded => t!("překročena kvóta", "quota exceeded"),
        K::ReadOnlyFilesystem => t!("disk je jen pro čtení", "the disk is read-only"),
        K::DirectoryNotEmpty => t!("adresář není prázdný", "folder is not empty"),
        K::IsADirectory => t!("je to adresář", "is a folder"),
        K::NotADirectory => t!("není to adresář", "not a folder"),
        K::InvalidFilename => t!("neplatný název", "invalid name"),
        K::FileTooLarge => t!("soubor je pro cílový disk příliš velký", "the file is too large for the target disk"),
        K::ResourceBusy => t!("soubor se právě používá", "the file is in use"),
        K::ExecutableFileBusy => t!("program právě běží", "the program is running"),
        K::StaleNetworkFileHandle => t!("síťový soubor už není platný", "stale network file handle"),
        K::TooManyLinks => t!("příliš mnoho odkazů", "too many links"),
        K::Unsupported => t!("tento disk to neumí", "not supported by this disk"),
        K::Interrupted => t!("přerušeno", "interrupted"),
        _ => return err.to_string(),
    };
    text.to_string()
}

/// Why an attempt did not produce a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The user skipped it (or skips all errors).
    Skip,
    /// The user chose the offered alternative.
    Alternative,
    Cancel,
}

/// The operation was cancelled: unwind to the top.
#[derive(Debug)]
pub(crate) struct Cancelled;

/// State shared by every operation: progress, errors, the user.
pub(crate) struct Ctx<'a> {
    control: &'a Control,
    ui: &'a mut dyn Ui,
    pub(crate) progress: Progress,
    skip_all: bool,
    errors: Vec<(PathBuf, String)>,
}

impl<'a> Ctx<'a> {
    pub(crate) fn new(control: &'a Control, ui: &'a mut dyn Ui) -> Self {
        Self { control, ui, progress: Progress::default(), skip_all: false, errors: Vec::new() }
    }

    pub(crate) const fn control(&self) -> &'a Control {
        self.control
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.control.is_cancelled()
    }

    pub(crate) fn cancel(&self) {
        self.control.cancel();
    }

    /// Waits while paused. False when cancelled.
    pub(crate) fn proceed(&self) -> bool {
        self.control.proceed()
    }

    fn show(&mut self) {
        self.ui.progress(&self.progress);
    }

    /// Starts an item: what is processed, where it goes, how big it is.
    pub(crate) fn begin(&mut self, path: &Path, target: Option<&Path>, size: u64) {
        path.clone_into(&mut self.progress.current);
        self.progress.target = target.map(Path::to_path_buf);
        self.progress.file_done = 0;
        self.progress.file_total = size;
        self.show();
    }

    /// The current item goes somewhere else (renamed after a conflict).
    pub(crate) fn retarget(&mut self, target: &Path) {
        self.progress.target = Some(target.to_path_buf());
    }

    pub(crate) fn add_bytes(&mut self, bytes: u64) {
        self.progress.file_done += bytes;
        self.progress.done_bytes += bytes;
        self.show();
    }

    /// Takes back the bytes of the current item (it starts over).
    pub(crate) fn rewind(&mut self) {
        self.progress.done_bytes -= self.progress.file_done.min(self.progress.done_bytes);
        self.progress.file_done = 0;
    }

    /// Finishes an item. Bytes not copied (skipped, cloned, linked) count as
    /// done, so the total still adds up.
    pub(crate) fn finish(&mut self) {
        let left = self.progress.file_total.saturating_sub(self.progress.file_done);
        self.progress.done_bytes += left;
        self.progress.file_done = self.progress.file_total;
        self.progress.done_items += 1;
        self.show();
    }

    /// Counts a whole subtree as done (renamed or skipped at once).
    pub(crate) fn account(&mut self, size: TreeSize) {
        self.progress.done_items += size.items();
        self.progress.done_bytes += size.bytes;
        self.show();
    }

    /// Records a problem no answer can fix; the item is skipped.
    pub(crate) fn fail(&mut self, path: &Path, message: impl Into<String>) {
        self.errors.push((path.to_path_buf(), message.into()));
    }

    pub(crate) fn conflict(&mut self, conflict: &Conflict) -> Answer {
        self.show();
        self.ui.conflict(conflict)
    }

    /// Runs `op` until it succeeds or the user gives up on it.
    pub(crate) fn attempt<T>(
        &mut self,
        path: &Path,
        action: &str,
        op: impl FnMut(&mut Self) -> io::Result<T>,
    ) -> Result<T, Stop> {
        self.attempt_or(path, action, None, op)
    }

    /// Like [`Self::attempt`], offering `alternative` as one more answer.
    pub(crate) fn attempt_or<T>(
        &mut self,
        path: &Path,
        action: &str,
        alternative: Option<&str>,
        mut op: impl FnMut(&mut Self) -> io::Result<T>,
    ) -> Result<T, Stop> {
        loop {
            if self.cancelled() {
                return Err(Stop::Cancel);
            }
            let err = match op(self) {
                Ok(value) => return Ok(value),
                Err(err) => err,
            };
            if self.cancelled() {
                return Err(Stop::Cancel);
            }
            let message = describe(&err);
            let record = format!("{action}: {message}");
            if self.skip_all {
                self.fail(path, record);
                return Err(Stop::Skip);
            }
            let failure = Failure {
                path: path.to_path_buf(),
                action: action.to_string(),
                message,
                alternative: alternative.map(str::to_string),
            };
            self.show();
            match self.ui.error(&failure) {
                ErrorChoice::Retry => {}
                ErrorChoice::Skip => {
                    self.fail(path, record);
                    return Err(Stop::Skip);
                }
                ErrorChoice::SkipAll => {
                    self.skip_all = true;
                    self.fail(path, record);
                    return Err(Stop::Skip);
                }
                ErrorChoice::Alternative if alternative.is_some() => return Err(Stop::Alternative),
                ErrorChoice::Alternative | ErrorChoice::Cancel => {
                    self.cancel();
                    return Err(Stop::Cancel);
                }
            }
        }
    }

    pub(crate) fn into_report(self, done: usize) -> Report {
        Report {
            done,
            errors: self.errors,
            cancelled: self.control.is_cancelled(),
            sizes: Vec::new(),
            different: Vec::new(),
        }
    }
}

/// For a failed [`Ctx::attempt`] inside a function returning
/// `Result<bool, Cancelled>`: a cancel unwinds, a skip returns `Ok(false)`.
macro_rules! step {
    ($attempt:expr) => {
        match $attempt {
            Ok(value) => value,
            Err($crate::ops::Stop::Cancel) => return Err($crate::ops::Cancelled),
            Err(_) => return Ok(false),
        }
    };
}
pub(crate) use step;
