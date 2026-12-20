//! The search itself: directories walked in parallel (honouring
//! `.gitignore` when asked), names, sizes and dates checked, contents
//! searched on the same worker threads.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use ignore::{WalkBuilder, WalkState};
use nearmc_core::MaskSet;

use crate::content::{Found, Matcher};
use crate::criteria::Criteria;

/// Kernel file systems that only waste time (and may hang a reader), left
/// out unless the search starts inside them.
#[cfg(target_os = "linux")]
const VIRTUAL: &[&str] = &["/proc", "/sys", "/dev"];
#[cfg(not(target_os = "linux"))]
const VIRTUAL: &[&str] = &[];

/// A file or directory that matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Where the text is (a content search).
    pub found: Option<Found>,
}

#[derive(Default)]
struct Shared {
    hits: Mutex<Vec<Hit>>,
    files: AtomicU64,
    bytes: AtomicU64,
    errors: AtomicU64,
    current: Mutex<PathBuf>,
    cancel: AtomicBool,
    done: AtomicBool,
    took: Mutex<Option<Duration>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A search running in the background. Dropping it stops it.
pub struct Search {
    shared: Arc<Shared>,
    started: Instant,
}

impl Search {
    /// Starts searching on other threads.
    #[must_use]
    pub fn start(criteria: Criteria, matcher: Option<Matcher>) -> Self {
        let shared = Arc::new(Shared::default());
        let started = Instant::now();
        let worker = Arc::clone(&shared);
        thread::spawn(move || {
            run(&criteria, matcher.as_ref(), &worker);
            *lock(&worker.took) = Some(started.elapsed());
            worker.done.store(true, Ordering::Release);
        });
        Self { shared, started }
    }

    /// The hits found since the last call.
    #[must_use]
    pub fn take_hits(&self) -> Vec<Hit> {
        std::mem::take(&mut *lock(&self.shared.hits))
    }

    /// Files looked at so far.
    #[must_use]
    pub fn files(&self) -> u64 {
        self.shared.files.load(Ordering::Relaxed)
    }

    /// Bytes of contents read so far.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.shared.bytes.load(Ordering::Relaxed)
    }

    /// Directories and files that could not be read.
    #[must_use]
    pub fn errors(&self) -> u64 {
        self.shared.errors.load(Ordering::Relaxed)
    }

    /// The directory being searched.
    #[must_use]
    pub fn current(&self) -> PathBuf {
        lock(&self.shared.current).clone()
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Relaxed)
    }

    /// The search ended (all searched, or cancelled and stopped).
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.shared.done.load(Ordering::Acquire)
    }

    /// Time spent, up to the end once it is done.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        lock(&self.shared.took).unwrap_or_else(|| self.started.elapsed())
    }

    /// Waits for the end and returns every hit, sorted by path (tests and
    /// callers without a screen).
    #[must_use]
    pub fn wait(self) -> Vec<Hit> {
        let mut hits = Vec::new();
        while !self.is_done() {
            hits.extend(self.take_hits());
            thread::sleep(Duration::from_millis(5));
        }
        hits.extend(self.take_hits());
        hits.sort_by(|a, b| a.path.cmp(&b.path));
        hits
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn run(criteria: &Criteria, matcher: Option<&Matcher>, shared: &Shared) {
    let masks = MaskSet::new(&criteria.masks);
    let ignore = criteria.gitignore;
    let mut builder = WalkBuilder::new(&criteria.root);
    builder
        .hidden(!criteria.hidden)
        .ignore(ignore)
        .git_ignore(ignore)
        .git_global(ignore)
        .git_exclude(ignore)
        .parents(ignore)
        .follow_links(criteria.follow_links)
        .max_depth(if criteria.recursive { None } else { Some(1) });
    let inside_virtual = VIRTUAL.iter().any(|v| criteria.root.starts_with(v));
    if !inside_virtual {
        builder.filter_entry(|entry| !(entry.depth() > 0 && VIRTUAL.iter().any(|v| entry.path() == Path::new(v))));
    }
    builder.build_parallel().run(|| {
        let masks = &masks;
        Box::new(move |result| {
            if shared.cancel.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            match result {
                Ok(entry) => visit(&entry, criteria, masks, matcher, shared),
                Err(_) => {
                    shared.errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            WalkState::Continue
        })
    });
}

fn visit(entry: &ignore::DirEntry, criteria: &Criteria, masks: &MaskSet, matcher: Option<&Matcher>, shared: &Shared) {
    if entry.depth() == 0 {
        return;
    }
    let Some(file_type) = entry.file_type() else { return };
    let path = entry.path();
    let name = entry.file_name().to_string_lossy();
    let dated = |modified: Option<SystemTime>| {
        criteria.newer_than.is_none_or(|t| modified.is_some_and(|m| m >= t))
            && criteria.older_than.is_none_or(|t| modified.is_some_and(|m| m <= t))
    };
    let push = |hit: Hit| lock(&shared.hits).push(hit);
    let wants_dir = criteria.dirs && matcher.is_none() && masks.matches(&name);
    if file_type.is_dir() {
        if let Ok(mut current) = shared.current.try_lock() {
            path.clone_into(&mut current);
        }
        if wants_dir {
            let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
            if dated(modified) {
                push(Hit { path: path.to_path_buf(), dir: true, size: 0, modified, found: None });
            }
        }
        return;
    }
    shared.files.fetch_add(1, Ordering::Relaxed);
    if !masks.matches(&name) {
        return;
    }
    // A link counts as what it points to.
    let meta = if file_type.is_symlink() { fs::metadata(path) } else { fs::symlink_metadata(path) };
    let Ok(meta) = meta else {
        // A broken link has no size, date or contents.
        let plain = matcher.is_none()
            && criteria.min_size.is_none()
            && criteria.max_size.is_none()
            && criteria.newer_than.is_none()
            && criteria.older_than.is_none();
        if plain {
            push(Hit { path: path.to_path_buf(), dir: false, size: 0, modified: None, found: None });
        }
        return;
    };
    let modified = meta.modified().ok();
    if meta.is_dir() {
        if wants_dir && dated(modified) {
            push(Hit { path: path.to_path_buf(), dir: true, size: 0, modified, found: None });
        }
        return;
    }
    let size = meta.len();
    if criteria.min_size.is_some_and(|min| size < min) || criteria.max_size.is_some_and(|max| size > max) {
        return;
    }
    if !dated(modified) {
        return;
    }
    let found = match matcher {
        // Only regular files are read: a pipe or a device could block forever.
        Some(_) if !meta.is_file() || size == 0 => return,
        Some(matcher) => match matcher.search_file(path, &shared.bytes, &shared.cancel) {
            Ok(Some(found)) => Some(found),
            Ok(None) => return,
            Err(_) => {
                shared.errors.fetch_add(1, Ordering::Relaxed);
                return;
            }
        },
        None => None,
    };
    push(Hit { path: path.to_path_buf(), dir: false, size, modified, found });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::criteria::{ContentQuery, Encodings};
    use nearmc_viewer::Query;

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src/app")).unwrap();
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::write(root.join("README.md"), "# Projekt\nTODO: napsat návod\n").unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {\n    // TODO uklidit\n}\n").unwrap();
        fs::write(root.join("src/app/view.rs"), vec![b'x'; 5000]).unwrap();
        fs::write(root.join("target/debug/build.rs"), "// TODO generated\n").unwrap();
        fs::write(root.join(".env"), "TAJNE=1\n").unwrap();
        dir
    }

    /// Paths below `root`, with `/` on every system.
    fn names(root: &Path, hits: &[Hit]) -> Vec<String> {
        hits.iter().map(|h| h.path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")).collect()
    }

    fn todo() -> Matcher {
        let query = Query { text: "todo".into(), ..Query::default() };
        Matcher::new(&ContentQuery { query, regex: false, encodings: Encodings::Auto }).unwrap()
    }

    #[test]
    fn names_contents_and_gitignore() {
        let dir = tree();
        let root = dir.path();
        let all = Criteria { masks: "*.rs".into(), ..Criteria::new(root.to_path_buf()) };
        let hits = Search::start(all.clone(), None).wait();
        assert_eq!(names(root, &hits), ["src/app/view.rs", "src/main.rs", "target/debug/build.rs"]);
        let ignoring = Criteria { gitignore: true, ..all.clone() };
        assert_eq!(names(root, &Search::start(ignoring, None).wait()), ["src/app/view.rs", "src/main.rs"]);
        let shallow = Criteria { masks: String::new(), recursive: false, hidden: false, ..all.clone() };
        assert_eq!(names(root, &Search::start(shallow, None).wait()), ["README.md"]);
        let content = Criteria { masks: String::new(), gitignore: true, ..all };
        let hits = Search::start(content, Some(todo())).wait();
        assert_eq!(names(root, &hits), ["README.md", "src/main.rs"]);
        let found = hits[1].found.as_ref().unwrap();
        assert_eq!((found.line, found.snippet.as_str()), (2, "// TODO uklidit"));
    }

    #[test]
    fn sizes_dates_and_directories() {
        let dir = tree();
        let root = dir.path();
        let big = Criteria { min_size: Some(1000), ..Criteria::new(root.to_path_buf()) };
        assert_eq!(names(root, &Search::start(big, None).wait()), ["src/app/view.rs"]);
        let small = Criteria { max_size: Some(20), masks: "*.rs".into(), ..Criteria::new(root.to_path_buf()) };
        assert_eq!(names(root, &Search::start(small, None).wait()), ["target/debug/build.rs"]);
        let future = SystemTime::now() + Duration::from_secs(3600);
        let none = Criteria { newer_than: Some(future), ..Criteria::new(root.to_path_buf()) };
        assert_eq!(Search::start(none, None).wait(), []);
        let old = Criteria { older_than: Some(future), masks: "README.md".into(), ..Criteria::new(root.to_path_buf()) };
        assert_eq!(Search::start(old, None).wait().len(), 1);
        let dirs = Criteria { dirs: true, masks: "app,debug".into(), ..Criteria::new(root.to_path_buf()) };
        let hits = Search::start(dirs, None).wait();
        assert_eq!(names(root, &hits), ["src/app", "target/debug"]);
        assert!(hits.iter().all(|h| h.dir));
    }

    #[test]
    fn counts_and_cancel() {
        let dir = tree();
        let search = Search::start(Criteria::new(dir.path().to_path_buf()), Some(todo()));
        while !search.is_done() {
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(search.files(), 6);
        assert!(search.bytes() > 5000);
        assert_eq!(search.errors(), 0);
        let elapsed = search.elapsed();
        thread::sleep(Duration::from_millis(5));
        assert_eq!(search.elapsed(), elapsed, "the time stops at the end");
        let cancelled = Search::start(Criteria::new(dir.path().to_path_buf()), None);
        cancelled.cancel();
        assert!(cancelled.is_cancelled());
        let _ = cancelled.wait();
    }
}
