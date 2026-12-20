//! Directories on SFTP servers, shown as `sftp://name/path`, where `name`
//! is an open connection of [`nearmc_net::remote`] (an alias from
//! `~/.ssh/config` or `user@host:port`).
//!
//! Listing needs the connection to be open already: connecting asks the
//! user questions (host key, password), and that is the app's business.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nearmc_core::{Entry, EntryKind, t, tf};
use nearmc_net::remote::{self as net, Kind, Remote, RemoteEntry};

pub use crate::ops::remote::{delete, transfer};

/// The scheme in front of remote paths.
pub const SCHEME: &str = "sftp://";

/// Splits `sftp://name/abs/path` into the connection name and the path on
/// the server (`/` for the bare `sftp://name`).
#[must_use]
pub fn split(path: &Path) -> Option<(String, String)> {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    let text = text.replace('\\', "/");
    let rest = text.strip_prefix("sftp:")?.trim_start_matches('/');
    let (name, inner) = rest.split_once('/').unwrap_or((rest, ""));
    if name.is_empty() {
        return None;
    }
    let mut remote = String::from("/");
    for part in inner.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            let cut = remote.trim_end_matches('/').rfind('/').unwrap_or(0);
            remote.truncate(cut.max(1));
            continue;
        }
        if !remote.ends_with('/') {
            remote.push('/');
        }
        remote.push_str(part);
    }
    Some((name.to_string(), remote))
}

#[must_use]
pub fn is_remote(path: &Path) -> bool {
    split(path).is_some()
}

/// The panel path of `remote` on connection `name`.
#[must_use]
pub fn path_of(name: &str, remote: &str) -> PathBuf {
    PathBuf::from(format!("{SCHEME}{name}{}", if remote == "/" { "" } else { remote }))
}

/// The open connection behind `path`, and the path on the server.
///
/// # Errors
/// Not a remote path, or its connection is not open (any more).
pub fn connection(path: &Path) -> io::Result<(Arc<Remote>, String)> {
    let (name, remote) = split(path).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, t!("není to cesta na serveru", "not a server path"))
    })?;
    match net::get(&name) {
        Some(connection) => Ok((connection, remote)),
        None => Err(io::Error::new(
            io::ErrorKind::NotConnected,
            tf!("spojení s {name} není otevřené", "the connection to {name} is not open"),
        )),
    }
}

/// Lists a directory on a server.
///
/// # Errors
/// No connection, missing directory, no permission…
pub fn read_dir(path: &Path) -> io::Result<Vec<Entry>> {
    let (connection, dir) = connection(path)?;
    let items = connection.list(&dir)?;
    Ok(items.into_iter().map(|item| entry(&connection, &dir, item)).collect())
}

/// The entry of one path on a server (for the info panel and F3).
///
/// # Errors
/// No connection, or it does not exist.
pub fn stat(path: &Path) -> io::Result<Entry> {
    let (connection, remote) = connection(path)?;
    let item = connection.lstat(&remote)?;
    let parent = remote.rsplit_once('/').map_or("/", |(p, _)| if p.is_empty() { "/" } else { p }).to_string();
    Ok(entry(&connection, &parent, item))
}

/// Joins a name to a directory on the server.
#[must_use]
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

fn entry(connection: &Remote, dir: &str, item: RemoteEntry) -> Entry {
    let mut size = item.size;
    let mut link_target = None;
    let kind = match item.kind {
        Kind::Dir => {
            size = 0;
            EntryKind::Dir
        }
        Kind::File => EntryKind::File,
        Kind::Other => EntryKind::Other,
        Kind::Symlink => {
            let full = join(dir, &item.name);
            link_target = connection.read_link(&full).ok().map(PathBuf::from);
            match connection.stat(&full) {
                Ok(target) => {
                    size = if target.is_dir() { 0 } else { target.size };
                    EntryKind::Symlink { to_dir: target.is_dir(), broken: false }
                }
                Err(_) => EntryKind::Symlink { to_dir: false, broken: true },
            }
        }
    };
    let mut entry = Entry::new(item.name, kind);
    entry.size = size;
    entry.modified = item.modified;
    entry.accessed = item.accessed;
    entry.mode = if let EntryKind::Symlink { broken: false, .. } = kind { item.mode | 0o777 } else { item.mode };
    entry.uid = item.uid.unwrap_or(0);
    entry.gid = item.gid.unwrap_or(0);
    entry.owner = item.user.or_else(|| item.uid.map(|u| u.to_string())).map(Arc::from);
    entry.group = item.group.or_else(|| item.gid.map(|g| g.to_string())).map(Arc::from);
    entry.nlink = 1;
    entry.link_target = link_target;
    entry
}

/// Creates a directory on a server.
///
/// # Errors
/// No connection, it exists, no permission.
pub fn mkdir(path: &Path) -> io::Result<()> {
    let (connection, remote) = connection(path)?;
    connection.mkdir(&remote)
}

/// Creates a directory on a server with the missing ones above it
/// (F7 takes `a/b/c`).
///
/// # Errors
/// No connection, a file in the way, no permission.
pub fn mkdir_all(path: &Path) -> io::Result<()> {
    let (connection, remote) = connection(path)?;
    let mut done = String::new();
    for part in remote.split('/').filter(|p| !p.is_empty()) {
        done.push('/');
        done.push_str(part);
        match connection.stat(&done) {
            Ok(entry) if entry.is_dir() => {}
            Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{done} je soubor"))),
            Err(_) => connection.mkdir(&done)?,
        }
    }
    Ok(())
}

/// Renames within one server; never replaces an existing target.
///
/// # Errors
/// Another server, the target exists, no permission.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let (other, to) = connection(to)?;
    let (connection, from) = connection(from)?;
    if other.name() != connection.name() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            t!("přejmenovat lze jen v rámci jednoho serveru", "can only rename within one server"),
        ));
    }
    if connection.lstat(&to).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, t!("cíl už existuje", "the target already exists")));
    }
    connection.rename(&from, &to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let split = |p: &str| split(Path::new(p));
        assert_eq!(split("sftp://server/home/a"), Some(("server".into(), "/home/a".into())));
        assert_eq!(split("sftp://user@host:2222"), Some(("user@host:2222".into(), "/".into())));
        assert_eq!(split("sftp://h/a/b/../c/./"), Some(("h".into(), "/a/c".into())));
        assert_eq!(split("sftp://h/.."), Some(("h".into(), "/".into())));
        assert_eq!(split("sftp:"), None);
        assert_eq!(split("/home/sftp:/x"), None);
        assert_eq!(path_of("h", "/"), PathBuf::from("sftp://h"));
        assert_eq!(path_of("h", "/x/y"), PathBuf::from("sftp://h/x/y"));
        // What the panels do with paths keeps them remote.
        assert_eq!(split(&path_of("h", "/x").join("y").to_string_lossy()), Some(("h".into(), "/x/y".into())));
        assert_eq!(
            Path::new("sftp://h/x").parent().and_then(|p| split(&p.to_string_lossy())),
            Some(("h".into(), "/".into()))
        );
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/a", "b"), "/a/b");
    }
}
