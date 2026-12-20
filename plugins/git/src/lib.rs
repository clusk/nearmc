//! nearmc plugin: the `GIT` panel column with each entry's state in git
//! (`git status`), and commands for the repository and the current file.
//!
//! It runs the `git` program, so it does nothing where git is not
//! installed or outside a repository.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command as Process, Stdio};

use nearmc_core::t;
use nearmc_plugins::{Column, Command, Context, Effect, Entry, Plugin, Task, shell_quote};

#[must_use]
pub fn plugin() -> Plugin {
    Plugin::new(
        "git",
        "Git",
        t!(
            "sloupec GIT se stavem souborů, příkazy pro repozitář",
            "the GIT column with file states, repository commands"
        ),
    )
    .column(State)
    .command(Shell { label: ("Git: stav", "Git: status"), line: |_| Some("git status".into()) })
    .command(Shell {
        label: ("Git: změny souboru", "Git: changes of the file"),
        line: |ctx| file_line(ctx, "git diff --"),
    })
    .command(Shell {
        label: ("Git: historie souboru", "Git: history of the file"),
        line: |ctx| file_line(ctx, "git log --stat --follow --"),
    })
}

/// Whether `dir` is inside a git work tree (a `.git` above it).
fn in_repository(dir: &Path) -> bool {
    dir.ancestors().any(|a| a.join(".git").exists())
}

/// The output of `git -C dir <args>`, when it succeeds.
fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output =
        Process::new("git").arg("-C").arg(dir).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    output.status.success().then_some(output.stdout)
}

/// What the column shows for each name in a folder, from the output of
/// `git status --porcelain -z` (paths from the repository root) and the
/// folder's `prefix` in the repository: the two status letters for an
/// entry, `*` for a folder with changes inside.
fn states(porcelain: &[u8], prefix: &str) -> HashMap<OsString, String> {
    let mut out = HashMap::new();
    let mut records = porcelain.split(|&b| b == 0);
    while let Some(record) = records.next() {
        let record = String::from_utf8_lossy(record);
        let (Some(xy), Some(path)) = (record.get(..2), record.get(3..)) else { continue };
        // A rename or copy is followed by the old path.
        if xy.contains(['R', 'C']) {
            records.next();
        }
        if xy == "!!" {
            continue;
        }
        let Some(rest) = path.strip_prefix(prefix) else { continue };
        let rest = rest.trim_end_matches('/');
        let (name, inside) = match rest.split_once('/') {
            Some((name, _)) => (name, true),
            None => (rest, false),
        };
        if name.is_empty() {
            continue;
        }
        let state = if xy == "??" { "?".to_string() } else { xy.trim().to_string() };
        if inside {
            out.entry(OsString::from(name)).or_insert_with(|| "*".to_string());
        } else {
            out.insert(OsString::from(name), state);
        }
    }
    out
}

struct State;

impl Column for State {
    fn code(&self) -> &'static str {
        "GIT"
    }

    fn header(&self) -> String {
        "Git".into()
    }

    fn width(&self) -> u16 {
        3
    }

    fn values(&self, dir: &Path, _entries: &[Entry]) -> HashMap<OsString, String> {
        if !in_repository(dir) {
            return HashMap::new();
        }
        let Some(prefix) = git(dir, &["rev-parse", "--show-prefix"]) else { return HashMap::new() };
        let prefix = String::from_utf8_lossy(&prefix).trim().to_string();
        let args =
            ["-c", "core.quotepath=off", "status", "--porcelain=v1", "-z", "--untracked-files=normal", "--", "."];
        git(dir, &args).map_or_default(|out| states(&out, &prefix))
    }
}

/// `command` with the current file's name after it.
fn file_line(ctx: &Context, command: &str) -> Option<String> {
    let current = ctx.current.as_deref().filter(|p| p.is_file())?;
    let name = current.file_name()?.to_string_lossy();
    Some(format!("{command} {}", shell_quote(&name)))
}

/// A git command line run in the shell.
struct Shell {
    label: (&'static str, &'static str),
    line: fn(&Context) -> Option<String>,
}

impl Command for Shell {
    fn label(&self) -> String {
        t!(self.label.0, self.label.1).into()
    }

    fn available(&self, ctx: &Context) -> bool {
        in_repository(&ctx.dir) && (self.line)(ctx).is_some()
    }

    fn run(&self, ctx: &Context, _task: &mut dyn Task) -> Result<Effect, String> {
        Ok((self.line)(ctx).map_or(Effect::Nothing, Effect::Shell))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<OsString, String> {
        pairs.iter().map(|(k, v)| (OsString::from(k), (*v).to_string())).collect()
    }

    #[test]
    fn porcelain_to_states() {
        let out = b" M src/main.rs\0?? notes.txt\0R  new.rs\0old.rs\0A  src/sub/x.rs\0!! target/\0?? docs/\0";
        assert_eq!(states(out, ""), map(&[("src", "*"), ("notes.txt", "?"), ("new.rs", "R"), ("docs", "?")]));
        assert_eq!(states(out, "src/"), map(&[("main.rs", "M"), ("sub", "*")]));
    }

    #[test]
    fn column_in_a_real_repository() {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            Process::new("git").arg("-C").arg(dir.path()).args(args).output().is_ok_and(|o| o.status.success())
        };
        if !run(&["init", "-q"]) {
            return; // no git here
        }
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        std::fs::write(dir.path().join("b.txt"), "b").unwrap();
        assert!(run(&["add", "a.txt"]));
        let values = State.values(dir.path(), &[]);
        assert_eq!(values, map(&[("a.txt", "A"), ("b.txt", "?")]));
        assert!(State.values(&std::env::temp_dir(), &[]).is_empty() || in_repository(&std::env::temp_dir()));
    }

    #[test]
    fn commands_for_the_current_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join("my file.rs"), "").unwrap();
        let ctx = Context {
            dir: dir.path().to_path_buf(),
            current: Some(dir.path().join("my file.rs")),
            ..Context::default()
        };
        let plugin = plugin();
        let lines: Vec<Effect> =
            plugin.commands.iter().filter(|c| c.available(&ctx)).map(|c| c.run(&ctx, &mut NoTask).unwrap()).collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], Effect::Shell(format!("git diff -- {}", shell_quote("my file.rs"))));
        let outside = Context { dir: std::path::PathBuf::from("/"), ..ctx };
        assert!(!plugin.commands[0].available(&outside) || in_repository(Path::new("/")));
    }

    struct NoTask;

    impl Task for NoTask {
        fn progress(&mut self, _: &Path, _: u64, _: u64) {}

        fn proceed(&mut self) -> bool {
            true
        }
    }
}
