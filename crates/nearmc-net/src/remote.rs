//! A blocking face for the rest of nearmc: connections by name, kept open
//! and shared, and SFTP calls that wait for their answer. Every call runs on
//! one shared tokio runtime; callers are worker threads, never the UI.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use russh_sftp::client::SftpSession;
use russh_sftp::client::fs::{File, Metadata};
use russh_sftp::protocol::OpenFlags;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::runtime::Runtime;

use crate::error::{NetError, Result};
use crate::known_hosts::KnownHostsFile;
use crate::session::{self, Prompter, Session, Settings};

fn runtime() -> io::Result<&'static Runtime> {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
    }
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("nearmc-net").enable_all().build()?;
    Ok(RUNTIME.get_or_init(|| runtime))
}

type Registry = Mutex<HashMap<String, Arc<Remote>>>;

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::default)
}

/// What a directory entry on the server is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

/// One entry of a remote directory, or what `stat` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    /// Permission bits with the file type (`st_mode`), 0 when unknown.
    pub mode: u32,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub user: Option<String>,
    pub group: Option<String>,
}

impl RemoteEntry {
    fn new(name: String, meta: &Metadata) -> Self {
        let kind = if meta.is_dir() {
            Kind::Dir
        } else if meta.is_symlink() {
            Kind::Symlink
        } else if meta.is_regular() {
            Kind::File
        } else {
            Kind::Other
        };
        let time = |t: Option<u32>| t.map(|t| SystemTime::UNIX_EPOCH + Duration::from_secs(u64::from(t)));
        Self {
            name,
            kind,
            size: meta.size.unwrap_or(0),
            modified: time(meta.mtime),
            accessed: time(meta.atime),
            mode: meta.permissions.unwrap_or(0),
            uid: meta.uid,
            gid: meta.gid,
            user: meta.user.clone(),
            group: meta.group.clone(),
        }
    }

    #[must_use]
    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Dir
    }
}

/// An open connection with its SFTP channel.
pub struct Remote {
    name: String,
    session: Session,
    sftp: SftpSession,
    home: String,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote").field("name", &self.name).finish_non_exhaustive()
    }
}

/// The open connection called `name`, if there is one still alive.
#[must_use]
pub fn get(name: &str) -> Option<Arc<Remote>> {
    let mut open = registry().lock().unwrap_or_else(PoisonError::into_inner);
    match open.get(name) {
        Some(remote) if !remote.session.is_closed() => Some(Arc::clone(remote)),
        Some(_) => {
            open.remove(name);
            None
        }
        None => None,
    }
}

/// The connection to `name` (an alias from `~/.ssh/config` or
/// `[user@]host[:port]`): the open one, or a new one. `prompter` answers
/// questions about the host key and passwords.
///
/// # Errors
/// Why connecting or logging in failed.
pub fn connect(name: &str, prompter: Arc<dyn Prompter>) -> Result<Arc<Remote>> {
    connect_with(name, &Settings::load(), None, prompter)
}

/// [`connect`] with given settings and `known_hosts` (tests).
///
/// # Errors
/// See [`connect`].
pub fn connect_with(
    name: &str,
    settings: &Settings,
    known_hosts: Option<KnownHostsFile>,
    prompter: Arc<dyn Prompter>,
) -> Result<Arc<Remote>> {
    if let Some(remote) = get(name) {
        return Ok(remote);
    }
    let plan = settings.plan(name)?;
    let runtime = runtime()?;
    let remote = runtime.block_on(async {
        let session = session::connect(&plan, known_hosts, prompter).await?;
        let sftp = session.sftp().await?;
        let home = sftp.canonicalize(".").await.unwrap_or_else(|_| "/".to_string());
        Ok::<_, NetError>(Remote { name: name.to_string(), session, sftp, home })
    })?;
    let remote = Arc::new(remote);
    registry().lock().unwrap_or_else(PoisonError::into_inner).insert(name.to_string(), Arc::clone(&remote));
    Ok(remote)
}

/// Closes the connection called `name`.
pub fn disconnect(name: &str) {
    let removed = registry().lock().unwrap_or_else(PoisonError::into_inner).remove(name);
    if let (Some(remote), Ok(runtime)) = (removed, runtime()) {
        runtime.block_on(remote.session.disconnect());
    }
}

/// Names of the open connections.
#[must_use]
pub fn open_names() -> Vec<String> {
    let mut names: Vec<String> = registry().lock().unwrap_or_else(PoisonError::into_inner).keys().cloned().collect();
    names.sort();
    names
}

fn wait<T>(future: impl Future<Output = Result<T>>) -> io::Result<T> {
    runtime()?.block_on(future).map_err(io::Error::from)
}

impl Remote {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The directory the server starts in (usually the home directory).
    #[must_use]
    pub fn home(&self) -> &str {
        &self.home
    }

    /// The entries of directory `path`, without `.` and `..`; links are
    /// looked through for their kind (`link_kind`).
    ///
    /// # Errors
    /// Not a directory, no permission, connection lost…
    pub fn list(&self, path: &str) -> io::Result<Vec<RemoteEntry>> {
        wait(async {
            let entries = self.sftp.read_dir(path).await?;
            Ok(entries
                .filter(|e| e.file_name() != "." && e.file_name() != "..")
                .map(|e| RemoteEntry::new(e.file_name(), &e.metadata()))
                .collect())
        })
    }

    /// What `path` is, links followed.
    ///
    /// # Errors
    /// It does not exist, or the connection is gone.
    pub fn stat(&self, path: &str) -> io::Result<RemoteEntry> {
        wait(async { Ok(RemoteEntry::new(file_name(path), &self.sftp.metadata(path).await?)) })
    }

    /// What `path` is, a link itself.
    ///
    /// # Errors
    /// See [`Self::stat`].
    pub fn lstat(&self, path: &str) -> io::Result<RemoteEntry> {
        wait(async { Ok(RemoteEntry::new(file_name(path), &self.sftp.symlink_metadata(path).await?)) })
    }

    /// Where the link `path` points.
    ///
    /// # Errors
    /// Not a link, or missing.
    pub fn read_link(&self, path: &str) -> io::Result<String> {
        wait(async { Ok(self.sftp.read_link(path).await?) })
    }

    /// # Errors
    /// It exists already, the parent is missing, no permission.
    pub fn mkdir(&self, path: &str) -> io::Result<()> {
        wait(async { Ok(self.sftp.create_dir(path).await?) })
    }

    /// # Errors
    /// Missing, or no permission.
    pub fn remove_file(&self, path: &str) -> io::Result<()> {
        wait(async { Ok(self.sftp.remove_file(path).await?) })
    }

    /// Removes an empty directory.
    ///
    /// # Errors
    /// Not empty, missing, or no permission.
    pub fn remove_dir(&self, path: &str) -> io::Result<()> {
        wait(async { Ok(self.sftp.remove_dir(path).await?) })
    }

    /// # Errors
    /// Missing source, or the target exists (SFTP 3 does not overwrite).
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        wait(async { Ok(self.sftp.rename(from, to).await?) })
    }

    /// Makes a symbolic link at `path` pointing to `target`.
    ///
    /// # Errors
    /// It exists, or the server refuses.
    pub fn symlink(&self, path: &str, target: &str) -> io::Result<()> {
        // OpenSSH reads the two paths the other way round than the SFTP
        // draft says, and every client follows OpenSSH.
        wait(async { Ok(self.sftp.symlink(target, path).await?) })
    }

    /// Sets permission bits and/or times (where given).
    ///
    /// # Errors
    /// The server refuses.
    pub fn set_attributes(&self, path: &str, mode: Option<u32>, modified: Option<SystemTime>) -> io::Result<()> {
        let secs =
            |t: SystemTime| t.duration_since(SystemTime::UNIX_EPOCH).ok().and_then(|d| u32::try_from(d.as_secs()).ok());
        let time = modified.and_then(secs);
        let meta = Metadata { permissions: mode.map(|m| m & 0o7777), mtime: time, atime: time, ..Metadata::default() };
        wait(async { Ok(self.sftp.set_metadata(path, meta).await?) })
    }

    /// Opens `path` for reading.
    ///
    /// # Errors
    /// Missing, or no permission.
    pub fn open(&self, path: &str) -> io::Result<RemoteFile> {
        let file = wait(async { Ok(self.sftp.open(path).await?) })?;
        Ok(RemoteFile { file: Box::pin(file) })
    }

    /// Creates `path` for writing; with `new` only when it does not exist,
    /// otherwise truncating it.
    ///
    /// # Errors
    /// It exists (with `new`), or no permission.
    pub fn create(&self, path: &str, new: bool) -> io::Result<RemoteFile> {
        let mut flags = OpenFlags::CREATE | OpenFlags::WRITE;
        flags |= if new { OpenFlags::EXCLUDE } else { OpenFlags::TRUNCATE };
        let file = wait(async { Ok(self.sftp.open_with_flags(path, flags).await?) })?;
        Ok(RemoteFile { file: Box::pin(file) })
    }

    /// Opens `path` for appending at its end.
    ///
    /// # Errors
    /// Missing, or no permission.
    pub fn append(&self, path: &str) -> io::Result<RemoteFile> {
        let file = wait(async {
            let mut file = self.sftp.open_with_flags(path, OpenFlags::WRITE).await?;
            file.seek(io::SeekFrom::End(0)).await?;
            Ok(file)
        })?;
        Ok(RemoteFile { file: Box::pin(file) })
    }
}

/// An open remote file: blocking `Read` and `Write`.
pub struct RemoteFile {
    file: Pin<Box<File>>,
}

impl Read for RemoteFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        runtime()?.block_on(self.file.read(buf))
    }
}

impl Write for RemoteFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        runtime()?.block_on(self.file.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        runtime()?.block_on(self.file.flush())
    }
}

impl Drop for RemoteFile {
    fn drop(&mut self) {
        // Closes the handle on the server; nothing to do if that fails.
        if let Ok(runtime) = runtime() {
            let _ = runtime.block_on(self.file.shutdown());
        }
    }
}

/// The last part of a remote path.
#[must_use]
pub fn file_name(path: &str) -> String {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string()
}
