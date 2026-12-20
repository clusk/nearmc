//! Watching the panels' directories for changes.
//!
//! inotify (through `notify`) where the kernel sees every change. Where it
//! does not — the Windows drives of WSL (changes made from Windows),
//! network shares, FUSE — the directory's modification time is polled too.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::mounts;

/// Called (from a background thread) with the path something happened to:
/// the watched directory itself or an entry inside it.
pub type OnChange = Arc<dyn Fn(&Path) + Send + Sync>;

const POLL_INTERVAL: Duration = Duration::from_millis(1500);

struct Polled {
    path: PathBuf,
    modified: Option<SystemTime>,
}

type PolledSlots = Arc<Mutex<Vec<Option<Polled>>>>;

/// Watches one directory per slot (one slot per panel), non-recursively.
pub struct DirWatcher {
    native: Option<RecommendedWatcher>,
    slots: Vec<Option<PathBuf>>,
    polled: PolledSlots,
    poll_interval: Duration,
    poller_started: bool,
    stop: Arc<AtomicBool>,
    on_change: OnChange,
}

fn lock(polled: &PolledSlots) -> MutexGuard<'_, Vec<Option<Polled>>> {
    polled.lock().unwrap_or_else(PoisonError::into_inner)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl DirWatcher {
    #[must_use]
    pub fn new(slots: usize, on_change: OnChange) -> Self {
        let callback = Arc::clone(&on_change);
        let native = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            // Reading files is not a change.
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            for path in &event.paths {
                callback(path);
            }
        })
        .ok();
        Self::with(slots, on_change, native, POLL_INTERVAL)
    }

    fn with(slots: usize, on_change: OnChange, native: Option<RecommendedWatcher>, poll_interval: Duration) -> Self {
        Self {
            native,
            slots: vec![None; slots],
            polled: Arc::new(Mutex::new((0..slots).map(|_| None).collect())),
            poll_interval,
            poller_started: false,
            stop: Arc::new(AtomicBool::new(false)),
            on_change,
        }
    }

    /// Watches `path` in `slot`, replacing what the slot watched before.
    pub fn watch(&mut self, slot: usize, path: &Path) {
        if slot >= self.slots.len() || self.slots[slot].as_deref() == Some(path) {
            return;
        }
        let old = self.slots[slot].replace(path.to_path_buf());
        let mut native_ok = false;
        if let Some(native) = &mut self.native {
            if let Some(old) = old
                && !self.slots.iter().any(|s| s.as_deref() == Some(old.as_path()))
            {
                let _ = native.unwatch(&old);
            }
            native_ok = native.watch(path, RecursiveMode::NonRecursive).is_ok();
        }
        let poll = !native_ok || mounts::fs_type_of(path).is_some_and(|t| mounts::needs_polling(&t));
        let any = {
            let mut polled = lock(&self.polled);
            polled[slot] = poll.then(|| Polled { path: path.to_path_buf(), modified: modified(path) });
            polled.iter().any(Option::is_some)
        };
        if any && !self.poller_started {
            self.start_poller();
        }
    }

    /// Whether `slot` is polled (and not only watched by inotify).
    /// Stops watching for `slot` (a directory on a server: nothing local to
    /// watch).
    pub fn unwatch(&mut self, slot: usize) {
        let Some(old) = self.slots.get_mut(slot).and_then(Option::take) else { return };
        if let Some(native) = &mut self.native
            && !self.slots.iter().any(|s| s.as_deref() == Some(old.as_path()))
        {
            let _ = native.unwatch(&old);
        }
        if let Some(polled) = lock(&self.polled).get_mut(slot) {
            *polled = None;
        }
    }

    #[must_use]
    pub fn is_polled(&self, slot: usize) -> bool {
        lock(&self.polled).get(slot).is_some_and(Option::is_some)
    }

    fn start_poller(&mut self) {
        self.poller_started = true;
        let polled = Arc::clone(&self.polled);
        let stop = Arc::clone(&self.stop);
        let on_change = Arc::clone(&self.on_change);
        let tick = Duration::from_millis(50).min(self.poll_interval);
        let ticks = (self.poll_interval.as_millis() / tick.as_millis().max(1)).max(1);
        thread::spawn(move || {
            loop {
                for _ in 0..ticks {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(tick);
                }
                let watched: Vec<(usize, PathBuf, Option<SystemTime>)> = lock(&polled)
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, p)| p.as_ref().map(|p| (slot, p.path.clone(), p.modified)))
                    .collect();
                for (slot, path, before) in watched {
                    // Stat outside the lock: a network file system may be slow.
                    let now = modified(&path);
                    if now == before {
                        continue;
                    }
                    if let Some(Some(entry)) = lock(&polled).get_mut(slot)
                        && entry.path == path
                    {
                        entry.modified = now;
                    }
                    on_change(&path);
                }
            }
        });
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Instant;

    use super::*;

    fn collector() -> (OnChange, mpsc::Receiver<PathBuf>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let on_change: OnChange = Arc::new(move |path: &Path| {
            let _ = tx.lock().unwrap().send(path.to_path_buf());
        });
        (on_change, rx)
    }

    /// Waits until a change in or of `dir` is reported.
    fn wait_for(rx: &mpsc::Receiver<PathBuf>, dir: &Path) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(path) = rx.recv_timeout(Duration::from_millis(100))
                && (path == dir || path.parent() == Some(dir))
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn reports_changes_through_inotify() {
        let dir = tempfile::tempdir().unwrap();
        let (on_change, rx) = collector();
        let mut watcher = DirWatcher::new(2, on_change);
        watcher.watch(0, dir.path());
        std::fs::write(dir.path().join("new.txt"), b"x").unwrap();
        assert!(wait_for(&rx, dir.path()));
    }

    #[test]
    fn reports_changes_by_polling() {
        let dir = tempfile::tempdir().unwrap();
        let (on_change, rx) = collector();
        let mut watcher = DirWatcher::with(1, on_change, None, Duration::from_millis(100));
        watcher.watch(0, dir.path());
        assert!(watcher.is_polled(0));
        // Make sure the directory's time stamp can change.
        thread::sleep(Duration::from_millis(20));
        std::fs::write(dir.path().join("new.txt"), b"x").unwrap();
        assert!(wait_for(&rx, dir.path()));
    }

    #[test]
    fn switching_directories_stops_reporting_the_old_one() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let (on_change, rx) = collector();
        let mut watcher = DirWatcher::new(1, on_change);
        watcher.watch(0, old.path());
        watcher.watch(0, new.path());
        std::fs::write(old.path().join("ignored.txt"), b"x").unwrap();
        std::fs::write(new.path().join("seen.txt"), b"x").unwrap();
        assert!(wait_for(&rx, new.path()));
        assert!(rx.try_iter().all(|p| !p.starts_with(old.path())));
    }
}
