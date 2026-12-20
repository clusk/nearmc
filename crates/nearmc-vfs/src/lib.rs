//! File systems the panels can show: the local one and archives (read-only).
//! SFTP comes later behind the same [`Vfs`] trait.

pub mod archive;
pub mod fsinfo;
pub mod local;
pub mod mounts;
pub mod ops;
pub mod watch;

use std::io;
use std::path::Path;

use nearmc_core::Entry;

/// What a file system supports. The UI hides what is not available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "independent capability flags")]
pub struct Capabilities {
    pub permissions: bool,
    pub symlinks: bool,
    pub trash: bool,
    pub execute: bool,
}

/// A file system listing source. Calls block; the app runs them on worker
/// threads, never on the UI thread.
pub trait Vfs: Send + Sync {
    /// Lists `path` without the `..` entry.
    ///
    /// # Errors
    /// When the directory cannot be read (missing, no permission, …).
    fn read_dir(&self, path: &Path) -> io::Result<Vec<Entry>>;

    fn capabilities(&self) -> Capabilities;
}

pub use local::LocalFs;
pub use watch::DirWatcher;
