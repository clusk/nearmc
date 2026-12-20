use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::*;

/// A user who answers from a script and remembers what was asked.
type Hook<'a> = Box<dyn FnMut(&Failure) + 'a>;

#[derive(Default)]
struct Script<'a> {
    answers: VecDeque<Answer>,
    choices: VecDeque<ErrorChoice>,
    conflicts: Vec<Conflict>,
    failures: Vec<Failure>,
    last: Progress,
    /// Cancel once this many bytes are done.
    cancel_after: Option<(u64, &'a Control)>,
    /// Called on every error before answering (to fix the cause).
    on_error: Option<Hook<'a>>,
}

impl Ui for Script<'_> {
    fn progress(&mut self, progress: &Progress) {
        self.last = progress.clone();
        if let Some((bytes, control)) = self.cancel_after
            && progress.done_bytes >= bytes
        {
            control.cancel();
        }
    }

    fn conflict(&mut self, conflict: &Conflict) -> Answer {
        self.conflicts.push(conflict.clone());
        self.answers.pop_front().unwrap_or(Answer { resolution: Resolution::Cancel, for_all: false })
    }

    fn error(&mut self, failure: &Failure) -> ErrorChoice {
        if let Some(fix) = &mut self.on_error {
            fix(failure);
        }
        self.failures.push(failure.clone());
        self.choices.pop_front().unwrap_or(ErrorChoice::Cancel)
    }
}

fn answer(resolution: Resolution, for_all: bool) -> Answer {
    Answer { resolution, for_all }
}

fn tree(root: &Path) {
    fs::create_dir_all(root.join("src/deep")).unwrap();
    fs::write(root.join("src/a.txt"), b"aaa").unwrap();
    fs::write(root.join("src/deep/b.txt"), b"bbbb").unwrap();
}

fn copy_options() -> TransferOptions {
    TransferOptions::default()
}

fn move_options() -> TransferOptions {
    TransferOptions { mode: Mode::Move, ..TransferOptions::default() }
}

fn run(sources: &[PathBuf], target: &Path, options: TransferOptions, ui: &mut Script<'_>) -> Report {
    let control = Control::default();
    transfer(sources, target, false, options, &control, ui)
}

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn set_mtime(path: &Path, time: SystemTime) {
    fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
}

#[test]
fn copies_a_tree_into_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    fs::create_dir(dir.path().join("out")).unwrap();
    let mut ui = Script::default();
    let report = run(&[dir.path().join("src")], &dir.path().join("out"), copy_options(), &mut ui);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.done, 1);
    assert_eq!(read(dir.path().join("out/src/deep/b.txt")), "bbbb");
    assert!(dir.path().join("src/a.txt").exists());
    assert_eq!(ui.last.done_items, ui.last.total_items);
    assert_eq!((ui.last.done_bytes, ui.last.total_bytes), (7, 7));
}

#[test]
fn several_sources_go_into_a_new_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a"), b"1").unwrap();
    fs::write(dir.path().join("b"), b"2").unwrap();
    let mut ui = Script::default();
    let report = run(&[dir.path().join("a"), dir.path().join("b")], &dir.path().join("new"), copy_options(), &mut ui);
    assert_eq!(report.done, 2);
    assert_eq!(read(dir.path().join("new/b")), "2");
    // A single source and a free name: a copy under that name.
    run(&[dir.path().join("a")], &dir.path().join("c"), copy_options(), &mut ui);
    assert_eq!(read(dir.path().join("c")), "1");
    // A trailing slash (into) makes a directory even for one source.
    let control = Control::default();
    transfer(&[dir.path().join("a")], &dir.path().join("d"), true, copy_options(), &control, &mut ui);
    assert_eq!(read(dir.path().join("d/a")), "1");
}

#[test]
fn conflicts_are_asked_and_answered() {
    let dir = tempfile::tempdir().unwrap();
    let (src, out) = (dir.path().join("src"), dir.path().join("out"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&out).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(src.join(name), format!("new {name}")).unwrap();
        fs::write(out.join(name), format!("old {name}")).unwrap();
    }
    let sources: Vec<PathBuf> = ["a", "b", "c"].iter().map(|n| src.join(n)).collect();

    // Skip one, then overwrite the rest without asking again.
    let mut ui = Script::default();
    ui.answers.extend([answer(Resolution::Skip, false), answer(Resolution::Overwrite, true)]);
    let report = run(&sources, &out, copy_options(), &mut ui);
    assert_eq!(ui.conflicts.len(), 2, "the second answer was for all");
    assert_eq!(ui.conflicts[0].target, out.join("a"));
    assert!(ui.conflicts[0].can_append);
    assert_eq!(
        (read(out.join("a")), read(out.join("b")), read(out.join("c"))),
        ("old a".into(), "new b".into(), "new c".into())
    );
    assert_eq!(report.done, 2);
    // No temporary files are left behind.
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);

    // Rename and append.
    let mut ui = Script::default();
    ui.answers.extend([answer(Resolution::Rename(out.join("a-copy")), false), answer(Resolution::Append, false)]);
    run(&sources[..2], &out, copy_options(), &mut ui);
    assert_eq!(read(out.join("a-copy")), "new a");
    assert_eq!(read(out.join("b")), "new bnew b");

    // Cancel stops everything.
    let mut ui = Script::default();
    let report = run(&sources, &out, copy_options(), &mut ui);
    assert!(report.cancelled);
    assert_eq!(ui.conflicts.len(), 1);
}

#[test]
fn policies_decide_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let (src, out) = (dir.path().join("src"), dir.path().join("out"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&out).unwrap();
    let now = SystemTime::now();
    for (name, source_newer) in [("newer", true), ("older", false)] {
        fs::write(src.join(name), "source").unwrap();
        fs::write(out.join(name), "target").unwrap();
        let (s, t) =
            if source_newer { (now, now - Duration::from_secs(60)) } else { (now - Duration::from_secs(60), now) };
        set_mtime(&src.join(name), s);
        set_mtime(&out.join(name), t);
    }
    let sources = [src.join("newer"), src.join("older")];
    let mut ui = Script::default();
    let options = TransferOptions { existing: Existing::OverwriteOlder, ..copy_options() };
    run(&sources, &out, options, &mut ui);
    assert!(ui.conflicts.is_empty());
    assert_eq!((read(out.join("newer")), read(out.join("older"))), ("source".into(), "target".into()));

    let options = TransferOptions { existing: Existing::Skip, ..copy_options() };
    fs::write(src.join("newer"), "changed").unwrap();
    run(&sources, &out, options, &mut ui);
    assert_eq!(read(out.join("newer")), "source");

    let options = TransferOptions { existing: Existing::Rename, ..copy_options() };
    run(&sources, &out, options, &mut ui);
    assert_eq!(read(out.join("newer (2)")), "changed");
    assert_eq!(read(out.join("older (2)")), "source");
    assert!(ui.conflicts.is_empty());
}

#[test]
fn refuses_to_copy_onto_or_into_itself() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let mut ui = Script::default();
    let report = run(&[dir.path().join("src")], &dir.path().join("src/deep"), copy_options(), &mut ui);
    assert_eq!(report.done, 0);
    assert_eq!(report.errors.len(), 1);
    assert!(!dir.path().join("src/deep/src").exists());
    let report = run(&[dir.path().join("src/a.txt")], &dir.path().join("src"), copy_options(), &mut ui);
    assert_eq!(report.errors.len(), 1, "a file onto itself");
    assert_eq!(read(dir.path().join("src/a.txt")), "aaa");
}

#[test]
fn moves_rename_and_merge() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let mut ui = Script::default();
    let report = run(&[dir.path().join("src")], &dir.path().join("moved"), move_options(), &mut ui);
    assert_eq!(report.done, 1, "{:?}", report.errors);
    assert!(!dir.path().join("src").exists());
    assert_eq!(read(dir.path().join("moved/deep/b.txt")), "bbbb");

    // Into an existing directory that already has a "src": the two merge,
    // and a skipped file keeps its source (and so its directory).
    tree(dir.path());
    fs::write(dir.path().join("src/c.txt"), b"c").unwrap();
    fs::create_dir_all(dir.path().join("dest/src")).unwrap();
    fs::write(dir.path().join("dest/src/a.txt"), b"old").unwrap();
    let mut ui = Script::default();
    ui.answers.push_back(answer(Resolution::Skip, false));
    let report = run(&[dir.path().join("src")], &dir.path().join("dest"), move_options(), &mut ui);
    assert_eq!(report.done, 0, "a.txt was skipped");
    assert_eq!(ui.conflicts.len(), 1);
    assert_eq!(read(dir.path().join("src/a.txt")), "aaa", "the skipped file stays");
    assert!(!dir.path().join("src/deep").exists() && !dir.path().join("src/c.txt").exists(), "the rest moved");
    assert_eq!(read(dir.path().join("dest/src/a.txt")), "old");
    assert_eq!(read(dir.path().join("dest/src/c.txt")), "c");
    assert_eq!(read(dir.path().join("dest/src/deep/b.txt")), "bbbb");
}

#[test]
fn a_move_overwrites_only_when_told() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a"), b"new").unwrap();
    fs::write(dir.path().join("b"), b"old").unwrap();
    let mut ui = Script::default();
    ui.answers.push_back(answer(Resolution::Overwrite, false));
    let report = run(&[dir.path().join("a")], &dir.path().join("b"), move_options(), &mut ui);
    assert_eq!(report.done, 1);
    assert_eq!(read(dir.path().join("b")), "new");
    assert!(!dir.path().join("a").exists());
}

/// A move to another file system copies, flushes, then deletes.
#[cfg(target_os = "linux")]
#[test]
fn moves_across_file_systems() {
    use std::os::unix::fs::MetadataExt;
    let shm = Path::new("/dev/shm");
    let dir = tempfile::tempdir().unwrap();
    let Ok(other) = tempfile::tempdir_in(shm) else { return };
    if fs::metadata(dir.path()).unwrap().dev() == fs::metadata(other.path()).unwrap().dev() {
        return;
    }
    tree(dir.path());
    std::os::unix::fs::symlink("a.txt", dir.path().join("src/link")).unwrap();
    let mut ui = Script::default();
    let report = run(&[dir.path().join("src")], other.path(), move_options(), &mut ui);
    assert_eq!(report.done, 1, "{:?}", report.errors);
    assert!(!dir.path().join("src").exists());
    assert_eq!(read(other.path().join("src/deep/b.txt")), "bbbb");
    assert_eq!(fs::read_link(other.path().join("src/link")).unwrap(), Path::new("a.txt"));
    assert_eq!(ui.last.done_bytes, ui.last.total_bytes);
}

#[cfg(unix)]
fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[cfg(unix)]
#[test]
fn errors_can_be_retried_or_skipped() {
    use std::os::unix::fs::PermissionsExt;
    if is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (src, out) = (dir.path().join("src"), dir.path().join("out"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&out).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(src.join(name), name).unwrap();
        fs::set_permissions(src.join(name), fs::Permissions::from_mode(0o000)).unwrap();
    }
    let sources: Vec<PathBuf> = ["a", "b", "c"].iter().map(|n| src.join(n)).collect();
    // The first error gets fixed and retried, the second is skipped, and
    // the third is skipped without asking (skip all).
    let fixed = src.join("a");
    let mut ui = Script {
        on_error: Some(Box::new(move |failure: &Failure| {
            if failure.path.ends_with("a") {
                fs::set_permissions(&fixed, fs::Permissions::from_mode(0o644)).unwrap();
            }
        })),
        ..Script::default()
    };
    ui.choices.extend([ErrorChoice::Retry, ErrorChoice::SkipAll]);
    let report = run(&sources, &out, copy_options(), &mut ui);
    assert_eq!(ui.failures.len(), 2);
    assert_eq!(ui.failures[0].message, "přístup odepřen");
    assert_eq!(read(out.join("a")), "a");
    assert!(!out.join("b").exists() && !out.join("c").exists());
    assert_eq!(report.errors.len(), 2);
    assert_eq!(report.done, 1);
}

#[cfg(unix)]
#[test]
fn attributes_are_preserved() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("script.sh");
    fs::write(&file, b"#!/bin/sh").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    let old = SystemTime::now() - Duration::from_hours(24);
    set_mtime(&file, old);
    #[cfg(target_os = "linux")]
    let xattr = rustix::fs::lsetxattr(&file, "user.nearmc", b"yes", rustix::fs::XattrFlags::empty()).is_ok();
    let mut ui = Script::default();
    run(std::slice::from_ref(&file), &dir.path().join("copy.sh"), copy_options(), &mut ui);
    let copy = fs::metadata(dir.path().join("copy.sh")).unwrap();
    assert_eq!(copy.mode() & 0o7777, 0o751);
    assert_eq!(copy.modified().unwrap(), old);
    #[cfg(target_os = "linux")]
    if xattr {
        let mut value = [0; 8];
        let len = rustix::fs::lgetxattr(dir.path().join("copy.sh"), "user.nearmc", &mut value[..]).unwrap();
        assert_eq!(&value[..len], b"yes");
    }
    // Without preserving, the time is the copy's own.
    let options = TransferOptions { preserve: false, ..copy_options() };
    run(&[file], &dir.path().join("plain.sh"), options, &mut ui);
    assert_ne!(fs::metadata(dir.path().join("plain.sh")).unwrap().modified().unwrap(), old);
}

#[cfg(unix)]
#[test]
fn sparse_files_stay_sparse() {
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sparse");
    let mut file = fs::File::create(&path).unwrap();
    file.seek(SeekFrom::Start(64 << 20)).unwrap();
    file.write_all(b"end").unwrap();
    drop(file);
    let mut ui = Script::default();
    run(std::slice::from_ref(&path), &dir.path().join("copy"), copy_options(), &mut ui);
    let (source, copy) = (fs::metadata(&path).unwrap(), fs::metadata(dir.path().join("copy")).unwrap());
    assert_eq!(copy.len(), source.len());
    // Only if the file system made the source sparse to begin with.
    if source.blocks() * 512 < source.len() / 2 {
        assert!(copy.blocks() * 512 < copy.len() / 2, "{} blocks", copy.blocks());
    }
    let mut tail = vec![0; 3];
    let copy = fs::File::open(dir.path().join("copy")).unwrap();
    std::os::unix::fs::FileExt::read_exact_at(&copy, &mut tail, 64 << 20).unwrap();
    assert_eq!(tail, b"end");
}

#[cfg(unix)]
#[test]
fn hard_links_and_symlinks() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let src = dir.path().join("src");
    fs::hard_link(src.join("a.txt"), src.join("a-link")).unwrap();
    std::os::unix::fs::symlink("deep", src.join("to-deep")).unwrap();
    std::os::unix::fs::symlink("..", src.join("deep/up")).unwrap();
    let mut ui = Script::default();
    let report = run(std::slice::from_ref(&src), &dir.path().join("copy"), copy_options(), &mut ui);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let copy = dir.path().join("copy");
    let (a, b) = (fs::metadata(copy.join("a.txt")).unwrap(), fs::metadata(copy.join("a-link")).unwrap());
    assert_eq!(a.ino(), b.ino(), "hard links stay linked");
    assert_eq!(fs::read_link(copy.join("to-deep")).unwrap(), Path::new("deep"));

    // Following links: the content is copied, and a loop is noticed.
    let options = TransferOptions { follow_links: true, ..copy_options() };
    let report = run(&[src], &dir.path().join("followed"), options, &mut ui);
    let followed = dir.path().join("followed");
    assert!(fs::symlink_metadata(followed.join("to-deep")).unwrap().is_dir());
    assert_eq!(read(followed.join("to-deep/b.txt")), "bbbb");
    assert!(report.errors.iter().any(|(_, e)| e.contains("smyčka")), "{:?}", report.errors);
}

#[test]
fn a_cancelled_copy_leaves_no_partial_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big");
    let len = 12u64 << 20;
    fs::write(&path, vec![7u8; usize::try_from(len).unwrap()]).unwrap();
    let control = Control::default();
    let mut ui = Script { cancel_after: Some((1, &control)), ..Script::default() };
    let report = transfer(&[path], &dir.path().join("copy"), false, copy_options(), &control, &mut ui);
    assert!(report.cancelled);
    // Cancelled in the middle, nothing is left. A clone (btrfs, APFS)
    // copies everything at once, before the cancel comes: then the copy
    // is whole.
    if let Ok(copy) = fs::metadata(dir.path().join("copy")) {
        assert_eq!(copy.len(), len, "a partial copy was left");
    }
}

#[test]
fn pausing_waits() {
    let control = Control::default();
    control.set_paused(true);
    let started = std::time::Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            control.set_paused(false);
        });
        assert!(control.proceed());
    });
    assert!(started.elapsed() >= Duration::from_millis(150));
    control.cancel();
    assert!(!control.proceed());
}

#[test]
fn deletes_permanently() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("src"), dir.path().join("link")).unwrap();
        let control = Control::default();
        delete(&[dir.path().join("link")], DeleteMode::Permanent, &control, &mut Script::default());
        assert!(dir.path().join("src/a.txt").exists(), "the link went, its target stays");
    }
    let control = Control::default();
    let mut ui = Script::default();
    let report = delete(&[dir.path().join("src")], DeleteMode::Permanent, &control, &mut ui);
    assert_eq!(report.done, 1);
    assert!(!dir.path().join("src").exists());
    assert_eq!(ui.last.done_items, ui.last.total_items);
}

#[test]
fn wiping() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let control = Control::default();
    let mut ui = Script::default();
    let report = delete(&[dir.path().join("src")], DeleteMode::Wipe, &control, &mut ui);
    assert_eq!(report.done, 1, "{:?}", report.errors);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "no renamed leftovers");
    assert_eq!(ui.last.done_bytes, 7);
}

#[cfg(unix)]
#[test]
fn wiping_spares_other_hard_links() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a"), b"keep me").unwrap();
    fs::hard_link(dir.path().join("a"), dir.path().join("b")).unwrap();
    let control = Control::default();
    let mut ui = Script::default();
    ui.choices.push_back(ErrorChoice::Alternative);
    let report = delete(&[dir.path().join("a")], DeleteMode::Wipe, &control, &mut ui);
    assert_eq!(report.done, 1);
    assert_eq!(ui.failures[0].alternative.as_deref(), Some("&Jen smazat"));
    assert!(!dir.path().join("a").exists());
    assert_eq!(read(dir.path().join("b")), "keep me");
}

#[cfg(unix)]
#[test]
fn links_of_every_kind() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let control = Control::default();
    let mut ui = Script::default();
    fs::create_dir(dir.path().join("links")).unwrap();
    let file = dir.path().join("src/a.txt");
    link(std::slice::from_ref(&file), &dir.path().join("links/abs"), false, LinkKind::Symbolic, &control, &mut ui);
    link(std::slice::from_ref(&file), &dir.path().join("links/rel"), false, LinkKind::Relative, &control, &mut ui);
    link(std::slice::from_ref(&file), &dir.path().join("links/hard"), false, LinkKind::Hard, &control, &mut ui);
    assert_eq!(fs::read_link(dir.path().join("links/abs")).unwrap(), file);
    assert_eq!(fs::read_link(dir.path().join("links/rel")).unwrap(), Path::new("../src/a.txt"));
    assert_eq!(read(dir.path().join("links/rel")), "aaa");
    assert_eq!(read(dir.path().join("links/hard")), "aaa");
    ui.choices.push_back(ErrorChoice::Skip);
    let report = link(&[dir.path().join("src")], &dir.path().join("links/d"), false, LinkKind::Hard, &control, &mut ui);
    assert_eq!(report.done, 0);
    assert!(ui.failures[0].message.contains("adresář"));
}

#[cfg(unix)]
#[test]
fn permissions_change_recursively() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let mode = |p: &str| fs::metadata(dir.path().join(p)).unwrap().permissions().mode() & 0o777;
    let control = Control::default();
    let mut ui = Script::default();
    chmod(&[dir.path().join("src/a.txt")], 0o100, 0o004, false, &control, &mut ui);
    assert_eq!(mode("src/a.txt") & 0o105, 0o100);
    // Removing read and execute from a tree still reaches inside it.
    let report = chmod(&[dir.path().join("src")], 0o000, 0o055, true, &control, &mut ui);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(mode("src") & 0o055, 0);
    fs::set_permissions(dir.path().join("src"), fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(mode("src/deep/b.txt") & 0o055, 0);
}

#[test]
fn sizes_of_directories() {
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let control = Control::default();
    let report = sizes(&[dir.path().join("src")], &control, &mut Script::default());
    assert_eq!(report.sizes, vec![(dir.path().join("src"), TreeSize { files: 2, dirs: 2, bytes: 7 })]);
}

#[test]
fn names_and_paths() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), b"").unwrap();
    fs::write(dir.path().join("a (2).txt"), b"").unwrap();
    assert_eq!(unique_name(&dir.path().join("a.txt")), dir.path().join("a (3).txt"));
    assert_eq!(unique_name(&dir.path().join("dir")), dir.path().join("dir (2)"));
    assert_eq!(relative_path(Path::new("/a/bin"), Path::new("/a/lib/x")), Path::new("../lib/x"));
    assert_eq!(relative_path(Path::new("/a"), Path::new("/a/x")), Path::new("x"));
    assert_eq!(relative_path(Path::new("/a/b"), Path::new("/a/b")), Path::new("."));
    let missing = fs::read(dir.path().join("missing")).unwrap_err();
    assert_eq!(describe(&missing), "neexistuje");
}

#[test]
fn mkdir_makes_parents() {
    let dir = tempfile::tempdir().unwrap();
    mkdir(&dir.path().join("a/b/c")).unwrap();
    assert!(mkdir(&dir.path().join("a")).is_err());
}

#[test]
fn compares_contents() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    let big = vec![7u8; (1 << 20) + 5];
    let mut changed = big.clone();
    *changed.last_mut().unwrap() = 8;
    for (name, left, right) in [
        ("same.bin", big.as_slice(), big.as_slice()),
        ("late.bin", big.as_slice(), changed.as_slice()),
        ("size.txt", b"abc".as_slice(), b"abcd".as_slice()),
        ("empty", b"".as_slice(), b"".as_slice()),
    ] {
        fs::write(a.join(name), left).unwrap();
        fs::write(b.join(name), right).unwrap();
    }
    let names = ["same.bin", "late.bin", "size.txt", "empty", "missing"];
    let pairs: Vec<(PathBuf, PathBuf)> = names.iter().map(|n| (a.join(n), b.join(n))).collect();
    let control = Control::default();
    let mut ui = Script::default();
    let report = compare(&pairs, &control, &mut ui);
    assert_eq!(report.different, [a.join("late.bin"), a.join("size.txt"), a.join("missing")]);
    assert_eq!(report.errors.len(), 1, "the missing file is an error");
    assert_eq!(report.done, 5);
    assert_eq!(ui.last.done_items, 5);
}

/// Up to a server and back, through `sftp://` paths, against a real sshd.
#[test]
fn remote_round_trip() {
    let Some(server) = nearmc_net::testing::server() else { return };
    let name = server.connect();
    let local = tempfile::tempdir().unwrap();
    tree(local.path());
    fs::write(local.path().join("src/c.txt"), "č".repeat(300_000)).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("a.txt", local.path().join("src/odkaz")).unwrap();
    let remote_dir = crate::remote::path_of(&name, &server.data.to_string_lossy());
    let control = Control::default();

    // Upload a whole tree.
    let mut ui = Script::default();
    let report =
        remote::transfer(&[local.path().join("src")], &remote_dir, true, Mode::Copy, Existing::Ask, &control, &mut ui);
    assert_eq!((report.done, report.errors.len()), (1, 0), "{:?}", report.errors);
    assert_eq!(ui.last.done_bytes, 3 + 4 + 600_000);
    assert_eq!(fs::read(server.data.join("src/deep/b.txt")).unwrap(), b"bbbb");
    assert_eq!(fs::read_to_string(server.data.join("src/c.txt")).unwrap(), "č".repeat(300_000));
    #[cfg(unix)]
    assert_eq!(fs::read_link(server.data.join("src/odkaz")).unwrap(), Path::new("a.txt"));

    // Listing.
    let listed = crate::Vfs::read_dir(&crate::LocalFs, &remote_dir.join("src")).unwrap();
    let mut names: Vec<_> = listed.iter().map(|e| (e.display.clone(), e.kind, e.size)).collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(names[0], ("a.txt".into(), nearmc_core::EntryKind::File, 3));
    assert_eq!(names[2], ("deep".into(), nearmc_core::EntryKind::Dir, 0));

    // Uploading again asks; overwrite one, then skip the rest.
    fs::write(local.path().join("src/a.txt"), b"new").unwrap();
    let mut ui = Script::default();
    ui.answers.push_back(answer(Resolution::Overwrite, false));
    ui.answers.push_back(answer(Resolution::Skip, true));
    let report =
        remote::transfer(&[local.path().join("src")], &remote_dir, true, Mode::Copy, Existing::Ask, &control, &mut ui);
    assert_eq!(report.errors.len(), 0, "{:?}", report.errors);
    assert_eq!(ui.conflicts[0].target, remote_dir.join("src/a.txt"));
    assert_eq!(fs::read(server.data.join("src/a.txt")).unwrap(), b"new");
    let leftovers: Vec<_> = fs::read_dir(server.data.join("src"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("nearmc"))
        .collect();
    assert!(leftovers.is_empty());

    // Download under a free name, then move on the server (a rename).
    let down = tempfile::tempdir().unwrap();
    fs::write(down.path().join("a.txt"), b"old").unwrap();
    let report = remote::transfer(
        &[remote_dir.join("src/a.txt")],
        down.path(),
        true,
        Mode::Copy,
        Existing::Rename,
        &control,
        &mut Script::default(),
    );
    assert_eq!(report.done, 1);
    assert_eq!(fs::read(down.path().join("a (2).txt")).unwrap(), b"new");
    let report = remote::transfer(
        &[remote_dir.join("src/deep")],
        &remote_dir,
        true,
        Mode::Move,
        Existing::Ask,
        &control,
        &mut Script::default(),
    );
    assert_eq!(report.done, 1);
    assert!(server.data.join("deep/b.txt").exists() && !server.data.join("src/deep").exists());

    // A move down: copied, then removed on the server.
    let report = remote::transfer(
        &[remote_dir.join("deep")],
        down.path(),
        true,
        Mode::Move,
        Existing::Ask,
        &control,
        &mut Script::default(),
    );
    assert_eq!(report.done, 1);
    assert_eq!(fs::read(down.path().join("deep/b.txt")).unwrap(), b"bbbb");
    assert!(!server.data.join("deep").exists());

    // A rename on the server (Shift+F6): the target is the new name.
    let report = remote::transfer(
        &[remote_dir.join("src/c.txt")],
        &remote_dir.join("src/d.txt"),
        false,
        Mode::Move,
        Existing::Ask,
        &control,
        &mut Script::default(),
    );
    assert_eq!(report.done, 1);
    assert!(server.data.join("src/d.txt").is_file() && !server.data.join("src/c.txt").exists());

    // Delete a tree on the server; links are removed, not followed.
    let report = remote::delete(&[remote_dir.join("src")], &control, &mut Script::default());
    assert_eq!((report.done, report.errors.len()), (1, 0));
    assert!(!server.data.join("src").exists());
    nearmc_net::remote::disconnect(&name);
}

// ---- harder cases: odd names, loops, failures in the middle -----------------

#[cfg(unix)]
/// Runs `work` on a thread and fails the test instead of hanging when it
/// does not end in time (a loop that is not noticed).
fn within<T: Send + 'static>(seconds: u64, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.recv_timeout(Duration::from_secs(seconds)).expect("the operation did not end")
}

/// A second file system for cross-device moves, when there is one.
#[cfg(unix)]
fn other_file_system(dir: &Path) -> Option<tempfile::TempDir> {
    use std::os::unix::fs::MetadataExt;
    let other = tempfile::tempdir_in("/dev/shm").ok()?;
    (fs::metadata(dir).ok()?.dev() != fs::metadata(other.path()).ok()?.dev()).then_some(other)
}

#[cfg(target_os = "linux")]
#[test]
fn names_that_are_not_utf8_survive() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    let bad = OsStr::from_bytes(b"bad\xff\xfe name.txt");
    let bad_dir = OsStr::from_bytes(b"dir\xc3(");
    let src = dir.path().join("src");
    fs::create_dir_all(src.join(bad_dir)).unwrap();
    fs::write(src.join(bad), b"x").unwrap();
    fs::write(src.join(bad_dir).join(bad), b"y").unwrap();

    let mut ui = Script::default();
    let report = run(std::slice::from_ref(&src), &dir.path().join("copy"), copy_options(), &mut ui);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(fs::read(dir.path().join("copy").join(bad_dir).join(bad)).unwrap(), b"y");

    let report = run(&[dir.path().join("copy")], &dir.path().join("moved"), move_options(), &mut ui);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(fs::read(dir.path().join("moved").join(bad)).unwrap(), b"x");

    let control = Control::default();
    let report = delete(&[dir.path().join("moved")], DeleteMode::Permanent, &control, &mut ui);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(!dir.path().join("moved").exists());
    assert!(src.join(bad).exists(), "the source of the copy stays");
}

#[cfg(unix)]
#[test]
fn symlink_loops_end() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::write(src.join("sub/file"), b"f").unwrap();
    std::os::unix::fs::symlink("..", src.join("sub/up")).unwrap();
    std::os::unix::fs::symlink(".", src.join("self")).unwrap();

    // Following links: the loops are reported (without asking), everything
    // else is copied.
    let (target, sources) = (dir.path().join("followed"), vec![src.clone()]);
    let report = within(30, move || {
        let options = TransferOptions { follow_links: true, ..copy_options() };
        run(&sources, &target, options, &mut Script::default())
    });
    assert_ne!(report.errors.len(), 0, "the loop is noticed");
    let loops = |m: &str| m.contains("smyčka") || m.contains("loop");
    assert!(report.errors.iter().all(|(_, m)| loops(m)), "{:?}", report.errors);
    assert!(!report.cancelled);
    assert_eq!(read(dir.path().join("followed/sub/file")), "f");

    // Not following: the links are copied as links.
    let mut ui = Script::default();
    let report = run(&[src], &dir.path().join("links"), copy_options(), &mut ui);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(fs::read_link(dir.path().join("links/sub/up")).unwrap(), Path::new(".."));

    // Deleting a tree with loops removes the links, not what they point to.
    let control = Control::default();
    let report = within(30, {
        let path = dir.path().join("links");
        move || delete(&[path], DeleteMode::Permanent, &control, &mut Script::default())
    });
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(dir.path().join("src/sub/file").exists());
}

#[cfg(unix)]
#[test]
fn a_cancelled_move_across_file_systems_keeps_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let Some(other) = other_file_system(dir.path()) else { return };
    let src = dir.path().join("src");
    fs::create_dir(&src).unwrap();
    let data = vec![3u8; 8 << 20];
    fs::write(src.join("small"), b"s").unwrap();
    fs::write(src.join("big"), &data).unwrap();
    let control = Control::default();
    let mut ui = Script { cancel_after: Some((1 << 20, &control)), ..Script::default() };
    let report = transfer(std::slice::from_ref(&src), other.path(), false, move_options(), &control, &mut ui);
    assert!(report.cancelled);
    // Whatever was not moved whole is still at its place.
    let moved_big = other.path().join("src/big");
    if fs::metadata(&moved_big).is_ok_and(|m| m.len() == data.len() as u64) {
        assert!(!src.join("big").exists() || fs::read(src.join("big")).unwrap() == data);
    } else {
        assert_eq!(fs::read(src.join("big")).unwrap(), data, "the source was lost");
        assert!(!moved_big.exists(), "a partial file was left");
    }
    assert!(src.join("small").exists() || read(other.path().join("src/small")) == "s");
}

#[cfg(unix)]
#[test]
fn a_move_with_an_unreadable_file_keeps_it() {
    use std::os::unix::fs::PermissionsExt;
    if is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let Some(other) = other_file_system(dir.path()) else { return };
    let src = dir.path().join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("ok"), b"ok").unwrap();
    fs::write(src.join("secret"), b"s").unwrap();
    fs::set_permissions(src.join("secret"), fs::Permissions::from_mode(0o000)).unwrap();
    let mut ui = Script::default();
    ui.choices.extend([ErrorChoice::Skip]);
    let report = run(std::slice::from_ref(&src), other.path(), move_options(), &mut ui);
    fs::set_permissions(src.join("secret"), fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert_eq!(read(other.path().join("src/ok")), "ok");
    assert!(!src.join("ok").exists(), "what was moved is gone from the source");
    assert_eq!(read(src.join("secret")), "s", "what could not be moved stays");
}

#[cfg(unix)]
#[test]
fn deleting_around_a_locked_folder() {
    use std::os::unix::fs::PermissionsExt;
    if is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    fs::create_dir_all(locked.join("inner")).unwrap();
    fs::write(locked.join("inner/file"), b"x").unwrap();
    fs::write(dir.path().join("free"), b"y").unwrap();
    // No write permission: its contents cannot be removed.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let control = Control::default();
    let mut ui = Script::default();
    ui.choices.extend([ErrorChoice::SkipAll]);
    let report = delete(&[locked.clone(), dir.path().join("free")], DeleteMode::Permanent, &control, &mut ui);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_ne!(report.errors.len(), 0);
    assert!(!report.cancelled, "skipping goes on with the rest");
    assert!(!dir.path().join("free").exists());
    // Its writable subfolder is emptied, but stays where it is.
    assert!(locked.join("inner").exists());
    assert!(!locked.join("inner/file").exists());
}

#[cfg(unix)]
#[test]
fn copying_into_a_read_only_folder_fails_cleanly() {
    use std::os::unix::fs::PermissionsExt;
    if is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    tree(dir.path());
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::set_permissions(&out, fs::Permissions::from_mode(0o555)).unwrap();
    for options in [copy_options(), move_options()] {
        let mut ui = Script::default();
        ui.choices.extend([ErrorChoice::SkipAll]);
        let report = run(&[dir.path().join("src")], &out, options, &mut ui);
        assert_ne!(report.errors.len(), 0);
        assert_eq!(read(dir.path().join("src/deep/b.txt")), "bbbb", "the source stays");
    }
    fs::set_permissions(&out, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}
