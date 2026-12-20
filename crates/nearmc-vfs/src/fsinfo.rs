//! Disk space and memory for the info panel (Ctrl+L).

use std::path::{Path, PathBuf};

use crate::mounts;

/// The file system that holds a path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskInfo {
    /// Where it is mounted (Linux).
    pub mount: Option<PathBuf>,
    /// What is mounted (a device, a share).
    pub source: Option<String>,
    pub fs_type: Option<String>,
    pub total: u64,
    /// Free for anyone (including what only root may use).
    pub free: u64,
    /// Free for this user.
    pub available: u64,
}

/// Sizes of the file system that holds `path`.
#[must_use]
pub fn disk_info(path: &Path) -> Option<DiskInfo> {
    let stats = fs4::statvfs(path).ok()?;
    let mount = mounts::mount_of(path);
    Some(DiskInfo {
        mount: mount.as_ref().map(|m| m.path.clone()),
        source: mount.as_ref().map(|m| m.source.clone()).filter(|s| !s.is_empty() && s != "none"),
        fs_type: mount.map(|m| m.fs_type),
        total: stats.total_space(),
        free: stats.free_space(),
        available: stats.available_space(),
    })
}

/// Memory and swap, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryInfo {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

/// Memory of the system (Linux, from `/proc/meminfo`).
#[must_use]
pub fn memory_info() -> Option<MemoryInfo> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

fn parse_meminfo(text: &str) -> Option<MemoryInfo> {
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(key)?.strip_prefix(':')?;
            let kib: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            Some(kib * 1024)
        })
    };
    Some(MemoryInfo {
        total: value("MemTotal")?,
        available: value("MemAvailable").or_else(|| value("MemFree"))?,
        swap_total: value("SwapTotal").unwrap_or(0),
        swap_free: value("SwapFree").unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_meminfo() {
        let text = "MemTotal:       16000000 kB\nMemFree:  100 kB\nMemAvailable:    8000000 kB\nSwapTotal: 0 kB\n";
        let info = parse_meminfo(text);
        assert_eq!(
            info,
            Some(MemoryInfo { total: 16_000_000 * 1024, available: 8_000_000 * 1024, swap_total: 0, swap_free: 0 })
        );
        assert_eq!(parse_meminfo("nothing"), None);
    }

    #[test]
    fn the_current_disk_has_a_size() {
        let dir = tempfile::tempdir().unwrap();
        let info = disk_info(dir.path()).unwrap();
        assert!(info.total > 0 && info.available <= info.total);
    }
}
