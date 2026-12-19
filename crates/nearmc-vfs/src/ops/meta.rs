//! Attributes of a copy: owner (where allowed), extended attributes,
//! permissions and times. All best effort: a file system that cannot store
//! something (a FAT stick, a Windows drive in WSL) must not fail the copy.

use std::fs::Metadata;
use std::path::Path;

/// Gives `dst` the attributes of `src` (`meta` is its metadata). `link`:
/// both are symbolic links, which have no permissions of their own.
pub(crate) fn apply(src: &Path, dst: &Path, meta: &Metadata, link: bool) {
    #[cfg(unix)]
    unix(src, dst, meta, link);
    #[cfg(not(unix))]
    other(src, dst, meta, link);
}

/// Gives `path` the current time, as a new file has (a clone takes the
/// source's times along).
#[cfg(target_vendor = "apple")]
pub(crate) fn touch(path: &Path) {
    use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, utimensat};
    let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else { return };
    #[allow(clippy::useless_conversion, reason = "a narrower type on some targets")]
    let now = Timespec {
        tv_sec: i64::try_from(now.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: i64::from(now.subsec_nanos()).try_into().unwrap_or(0),
    };
    let _ = utimensat(CWD, path, &Timestamps { last_access: now, last_modification: now }, AtFlags::empty());
}

#[cfg(unix)]
fn unix(src: &Path, dst: &Path, meta: &Metadata, link: bool) {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, lchown};
    // Changing the owner needs root; the group works for its members.
    if lchown(dst, Some(meta.uid()), Some(meta.gid())).is_err() {
        let _ = lchown(dst, None, Some(meta.gid()));
    }
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    xattrs(src, dst);
    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    let _ = src;
    // After chown, which clears set-user-ID bits.
    if !link {
        let _ = std::fs::set_permissions(dst, std::fs::Permissions::from_mode(meta.mode() & 0o7777));
    }
    times(dst, meta);
}

#[cfg(unix)]
fn times(dst: &Path, meta: &Metadata) {
    use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, utimensat};
    use std::os::unix::fs::MetadataExt;
    #[allow(clippy::useless_conversion, reason = "a narrower type on some targets")]
    let spec = |sec: i64, nsec: i64| Timespec { tv_sec: sec, tv_nsec: nsec.try_into().unwrap_or(0) };
    let times = Timestamps {
        last_access: spec(meta.atime(), meta.atime_nsec()),
        last_modification: spec(meta.mtime(), meta.mtime_nsec()),
    };
    let _ = utimensat(CWD, dst, &times, AtFlags::SYMLINK_NOFOLLOW);
}

/// Copies every extended attribute (ACLs and `SELinux` labels included,
/// where the target allows them).
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn xattrs(src: &Path, dst: &Path) {
    use rustix::fs::{XattrFlags, lgetxattr, llistxattr, lsetxattr};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let Ok(size) = rustix::fs::llistxattr_query(src) else { return };
    if size == 0 {
        return;
    }
    let mut names = vec![0; size];
    let Ok(len) = llistxattr(src, &mut names[..]) else { return };
    for name in names[..len.min(size)].split(|&b| b == 0).filter(|name| !name.is_empty()) {
        let name = OsStr::from_bytes(name);
        let Ok(size) = rustix::fs::lgetxattr_query(src, name) else { continue };
        let mut value = vec![0; size];
        if let Ok(len) = lgetxattr(src, name, &mut value[..]) {
            let _ = lsetxattr(dst, name, &value[..len.min(size)], XattrFlags::empty());
        }
    }
}

#[cfg(not(unix))]
fn other(_src: &Path, dst: &Path, meta: &Metadata, link: bool) {
    use std::fs::{FileTimes, OpenOptions};
    if link {
        return;
    }
    let mut times = FileTimes::new();
    if let Ok(time) = meta.accessed() {
        times = times.set_accessed(time);
    }
    if let Ok(time) = meta.modified() {
        times = times.set_modified(time);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        // Needed to open a directory.
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        if let Ok(time) = meta.created() {
            times = times.set_created(time);
        }
        let file =
            OpenOptions::new().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(dst);
        if let Ok(file) = file {
            let _ = file.set_times(times);
        }
    }
    #[cfg(not(windows))]
    let _ = (times, OpenOptions::new());
    // Read-only last: it would block setting the times.
    let _ = std::fs::set_permissions(dst, meta.permissions());
}
