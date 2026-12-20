//! Mount points for the location menu (FAR's "change drive", Alt+F1/F2).

use std::path::{Path, PathBuf};

/// A mounted file system worth offering in the location menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub path: PathBuf,
    pub fs_type: String,
}

/// File system types that hold user data (pseudo file systems are left out).
const DATA_FS: [&str; 16] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "fuseblk", "9p", "drvfs",
    "nfs", "cifs",
];

/// Mount points of data file systems, without `/` (the menu has it anyway)
/// and without WSL/system internals.
#[must_use]
pub fn list() -> Vec<Mount> {
    std::fs::read_to_string("/proc/self/mountinfo").map_or_else(|_| Vec::new(), |s| parse_mountinfo(&s))
}

/// Windows drives (`C:\\`, `D:\\`, …) that exist now; empty elsewhere.
/// A and B (floppies) are left out: asking about them can hang.
#[must_use]
pub fn drives() -> Vec<PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    ('C'..='Z').map(|letter| PathBuf::from(format!("{letter}:\\"))).filter(|root| root.exists()).collect()
}

/// File system type of the mount that holds `path` (the longest mount
/// point that is a prefix of it).
#[must_use]
pub fn fs_type_of(path: &Path) -> Option<String> {
    mount_of(path).map(|m| m.fs_type)
}

/// The mount that holds `path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountOf {
    pub path: PathBuf,
    pub fs_type: String,
    /// What is mounted: a device, a share, …
    pub source: String,
}

/// The mount that holds `path` (the longest mount point that is a prefix
/// of it); Linux only.
#[must_use]
pub fn mount_of(path: &Path) -> Option<MountOf> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    mount_in(&text, path)
}

#[cfg(test)]
fn fs_type_in(text: &str, path: &Path) -> Option<String> {
    mount_in(text, path).map(|m| m.fs_type)
}

fn mount_in(text: &str, path: &Path) -> Option<MountOf> {
    let mut best: Option<(usize, MountOf)> = None;
    for line in text.lines() {
        let Some(mount_point) = line.split(' ').nth(4) else { continue };
        let mut tail = line.split(" - ").nth(1).unwrap_or("").split(' ');
        let (Some(fs_type), source) = (tail.next(), tail.next().unwrap_or("")) else { continue };
        let mount_point = PathBuf::from(unescape(mount_point));
        let depth = mount_point.components().count();
        // Later lines win on equal depth: they are mounted over earlier ones.
        if path.starts_with(&mount_point) && best.as_ref().is_none_or(|(d, _)| depth >= *d) {
            let found = MountOf { path: mount_point, fs_type: fs_type.to_string(), source: unescape(source) };
            best = Some((depth, found));
        }
    }
    best.map(|(_, mount)| mount)
}

/// File systems where inotify misses changes made elsewhere: network
/// shares, FUSE, and the Windows drives of WSL (changes made from Windows).
#[must_use]
pub fn needs_polling(fs_type: &str) -> bool {
    matches!(fs_type, "9p" | "v9fs" | "drvfs" | "virtiofs" | "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs")
        || fs_type.starts_with("fuse")
}

fn parse_mountinfo(text: &str) -> Vec<Mount> {
    let mut mounts: Vec<Mount> = Vec::new();
    for line in text.lines() {
        // id parent major:minor root mountpoint options [optional...] - fstype source superoptions
        let mut fields = line.split(' ');
        let Some(mount_point) = fields.nth(4) else { continue };
        let Some(fs_type) = line.split(" - ").nth(1).and_then(|rest| rest.split(' ').next()) else { continue };
        let path = PathBuf::from(unescape(mount_point));
        let hidden =
            ["/proc", "/sys", "/dev", "/run", "/usr", "/boot", "/efi", "/mnt/wslg", "/mnt/wsl", "/init", "/snap"]
                .iter()
                .any(|p| path.starts_with(p))
                && !path.starts_with("/run/media");
        if path.as_os_str() == "/" || hidden || !DATA_FS.contains(&fs_type) {
            continue;
        }
        if !mounts.iter().any(|m| m.path == path) {
            mounts.push(Mount { path, fs_type: fs_type.to_string() });
        }
    }
    mounts.sort_by(|a, b| a.path.cmp(&b.path));
    mounts
}

/// Undoes the octal escapes of mountinfo (`\040` for a space, …).
fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let octal = |b: u8| (b'0'..=b'7').contains(&b).then(|| u32::from(b - b'0'));
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && let (Some(a), Some(b), Some(c)) = (octal(bytes[i + 1]), octal(bytes[i + 2]), octal(bytes[i + 3]))
            && let Ok(value) = u8::try_from(a * 64 + b * 8 + c)
        {
            out.push(value);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wsl_mountinfo() {
        let text = "\
22 1 8:48 / / rw,relatime - ext4 /dev/sdd rw
40 22 0:56 / /mnt/c rw,noatime - 9p C:\\134 rw,dirsync
41 22 0:57 / /mnt/my\\040disk rw - drvfs D:\\134 rw
50 22 0:5 / /proc rw - proc proc rw
51 22 0:58 / /usr/lib/wsl/drivers ro - 9p drivers ro
52 22 0:59 / /mnt/wslg rw - tmpfs none rw
";
        let mounts = parse_mountinfo(text);
        let paths: Vec<_> = mounts.iter().map(|m| m.path.to_string_lossy().into_owned()).collect();
        assert_eq!(paths, ["/mnt/c", "/mnt/my disk"]);
        assert_eq!(mounts[0].fs_type, "9p");
        assert_eq!(fs_type_in(text, Path::new("/mnt/c/Users")).as_deref(), Some("9p"));
        assert_eq!(fs_type_in(text, Path::new("/home/user")).as_deref(), Some("ext4"));
        assert_eq!(fs_type_in(text, Path::new("/mnt/my disk/x")).as_deref(), Some("drvfs"));
        assert!(needs_polling("9p") && needs_polling("fuse.sshfs") && !needs_polling("ext4"));
        let mount = mount_in(text, Path::new("/mnt/my disk/x"));
        assert_eq!(mount.map(|m| (m.path, m.source)), Some((PathBuf::from("/mnt/my disk"), "D:\\".to_string())));
    }
}
