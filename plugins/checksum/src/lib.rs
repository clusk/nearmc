//! nearmc plugin: SHA-256 checksums of the selected files (folders
//! included), a `SHA256SUMS` file written beside them, and checking files
//! against such a list.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use nearmc_core::{t, tf};
use nearmc_plugins::{Command, Context, Effect, Plugin, Task};
use sha2::{Digest as _, Sha256};

/// The list's name, as `sha256sum` users know it.
pub const SUMS: &str = "SHA256SUMS";

#[must_use]
pub fn plugin() -> Plugin {
    Plugin::new(
        "checksum",
        t!("Kontrolní součty", "Checksums"),
        t!("SHA-256 souborů, zápis a ověření SHA256SUMS", "SHA-256 of files, writing and checking SHA256SUMS"),
    )
    .command(Show)
    .command(Write)
    .command(Verify)
}

/// The files under `targets` (folders walked), sorted, with their sizes.
fn files(targets: &[PathBuf]) -> io::Result<Vec<(PathBuf, u64)>> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = targets.iter().rev().cloned().collect();
    while let Some(path) = stack.pop() {
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            let mut children: Vec<PathBuf> = fs::read_dir(&path)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
            children.sort();
            stack.extend(children.into_iter().rev());
        } else if meta.is_file() {
            out.push((path, meta.len()));
        }
    }
    Ok(out)
}

/// The SHA-256 of `path` in hex, reporting progress; `None` when cancelled.
fn hash(path: &Path, done: &mut u64, total: u64, task: &mut dyn Task) -> io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        if !task.proceed() {
            return Ok(None);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        *done += n as u64;
        task.progress(path, *done, total);
    }
    let mut hex = String::with_capacity(64);
    for b in hasher.finalize() {
        let _ = write!(hex, "{b:02x}");
    }
    Ok(Some(hex))
}

/// `path` relative to `base`, with `/` between names (as in `SHA256SUMS`).
fn relative(path: &Path, base: &Path) -> String {
    let rel = path.strip_prefix(base).unwrap_or(path);
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Lines `hash  name` for the targets; `None` when cancelled.
fn sums(ctx: &Context, task: &mut dyn Task) -> Result<Option<Vec<String>>, String> {
    let files = files(&ctx.targets()).map_err(|e| e.to_string())?;
    let total = files.iter().map(|(_, size)| size).sum();
    let mut done = 0;
    let mut lines = Vec::new();
    for (path, _) in &files {
        match hash(path, &mut done, total, task) {
            Ok(Some(hex)) => lines.push(format!("{hex}  {}", relative(path, &ctx.dir))),
            Ok(None) => return Ok(None),
            Err(err) => return Err(format!("{}: {err}", path.display())),
        }
    }
    Ok(Some(lines))
}

fn local_targets(ctx: &Context) -> bool {
    let targets = ctx.targets();
    !targets.is_empty() && targets.iter().all(|p| p.exists())
}

struct Show;

impl Command for Show {
    fn label(&self) -> String {
        t!("Spočítat SHA-256", "Compute SHA-256").into()
    }

    fn hint(&self) -> String {
        t!("vybrané soubory a adresáře", "selected files and folders").into()
    }

    fn available(&self, ctx: &Context) -> bool {
        local_targets(ctx)
    }

    fn run(&self, ctx: &Context, task: &mut dyn Task) -> Result<Effect, String> {
        let Some(mut lines) = sums(ctx, task)? else { return Ok(Effect::Nothing) };
        if lines.is_empty() {
            lines.push(t!("Žádné soubory.", "No files.").into());
        }
        Ok(Effect::Message { title: "SHA-256".into(), lines })
    }
}

struct Write;

impl Command for Write {
    fn label(&self) -> String {
        tf!("Zapsat {}", "Write {}", SUMS)
    }

    fn hint(&self) -> String {
        t!("do adresáře panelu", "into the panel's folder").into()
    }

    fn available(&self, ctx: &Context) -> bool {
        local_targets(ctx)
    }

    fn run(&self, ctx: &Context, task: &mut dyn Task) -> Result<Effect, String> {
        let Some(lines) = sums(ctx, task)? else { return Ok(Effect::Nothing) };
        // The list does not list itself.
        let lines: Vec<String> = lines.into_iter().filter(|l| !l.ends_with(&format!("  {SUMS}"))).collect();
        let path = ctx.dir.join(SUMS);
        let mut text = lines.join("\n");
        text.push('\n');
        fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Effect::GoTo(path))
    }
}

struct Verify;

impl Verify {
    fn is_list(path: &Path) -> bool {
        let name = path.file_name().map_or_default(|n| n.to_string_lossy().to_ascii_lowercase());
        name == "sha256sums" || name.ends_with(".sha256") || name.ends_with(".sha256sum")
    }
}

/// `hash  name` (or `hash *name`) of a `sha256sum` list.
fn parse(line: &str) -> Option<(&str, &str)> {
    let (hex, rest) = line.split_once(' ')?;
    let name = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('*'))?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) && !name.is_empty()).then_some((hex, name))
}

impl Command for Verify {
    fn label(&self) -> String {
        tf!("Ověřit podle {}", "Check against {}", SUMS)
    }

    fn hint(&self) -> String {
        t!("soubor pod kurzorem", "the file under the cursor").into()
    }

    fn available(&self, ctx: &Context) -> bool {
        ctx.current.as_deref().is_some_and(|p| Self::is_list(p) && p.is_file())
    }

    fn run(&self, ctx: &Context, task: &mut dyn Task) -> Result<Effect, String> {
        let Some(list) = &ctx.current else { return Ok(Effect::Nothing) };
        let text = fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?;
        let base = list.parent().unwrap_or(&ctx.dir);
        let entries: Vec<(&str, &str)> = text.lines().filter_map(|l| parse(l.trim_end_matches('\r'))).collect();
        if entries.is_empty() {
            return Err(t!("Soubor neobsahuje žádné součty SHA-256.", "The file has no SHA-256 sums.").into());
        }
        let total = entries.iter().map(|(_, name)| fs::metadata(base.join(name)).map_or(0, |m| m.len())).sum();
        let (mut done, mut ok, mut bad) = (0, 0, Vec::new());
        for (hex, name) in &entries {
            match hash(&base.join(name), &mut done, total, task) {
                Ok(Some(actual)) if actual.eq_ignore_ascii_case(hex) => ok += 1,
                Ok(Some(_)) => bad.push(tf!("{}: NESOUHLASÍ", "{}: FAILED", name)),
                Ok(None) => return Ok(Effect::Nothing),
                Err(err) => bad.push(format!("{name}: {err}")),
            }
        }
        let mut lines = vec![tf!("V pořádku: {} z {}", "OK: {} of {}", ok, entries.len())];
        lines.extend(bad);
        Ok(Effect::Message { title: "SHA-256".into(), lines })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;

    impl Task for Quiet {
        fn progress(&mut self, _: &Path, _: u64, _: u64) {}

        fn proceed(&mut self) -> bool {
            true
        }
    }

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn sums_of_files_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("abc.txt"), "abc").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub").join("empty"), "").unwrap();
        let ctx = Context {
            dir: dir.path().to_path_buf(),
            selected: vec![dir.path().join("abc.txt"), dir.path().join("sub")],
            ..Context::default()
        };
        let Effect::Message { lines, .. } = Show.run(&ctx, &mut Quiet).unwrap() else { panic!() };
        assert_eq!(lines[0], format!("{ABC}  abc.txt"));
        assert!(lines[1].ends_with("  sub/empty"));
    }

    #[test]
    fn writing_and_checking_a_list() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("abc.txt"), "abc").unwrap();
        let ctx =
            Context { dir: dir.path().to_path_buf(), current: Some(dir.path().join("abc.txt")), ..Context::default() };
        assert_eq!(Write.run(&ctx, &mut Quiet).unwrap(), Effect::GoTo(dir.path().join(SUMS)));
        assert_eq!(fs::read_to_string(dir.path().join(SUMS)).unwrap(), format!("{ABC}  abc.txt\n"));
        let check = Context { current: Some(dir.path().join(SUMS)), ..ctx };
        assert!(Verify.available(&check));
        let Effect::Message { lines, .. } = Verify.run(&check, &mut Quiet).unwrap() else { panic!() };
        assert_eq!(lines.len(), 1, "{lines:?}");
        fs::write(dir.path().join("abc.txt"), "abd").unwrap();
        let Effect::Message { lines, .. } = Verify.run(&check, &mut Quiet).unwrap() else { panic!() };
        assert_eq!(lines.len(), 2, "{lines:?}");
    }

    #[test]
    fn list_lines() {
        assert_eq!(parse(&format!("{ABC}  a b.txt")), Some((ABC, "a b.txt")));
        assert_eq!(parse(&format!("{ABC} *bin")), Some((ABC, "bin")));
        assert_eq!(parse("nonsense"), None);
    }
}
