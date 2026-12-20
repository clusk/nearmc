//! Start-up files that load the user's own configuration and then add the
//! prompt hook. They live in a temporary directory for the session's life.

use std::path::Path;

/// The function every shell runs before its prompt: status, then directory.
const BASH: &str = r#"# nearmc: the usual start-up files first, then the prompt hook.
if [ -f /etc/bash.bashrc ]; then . /etc/bash.bashrc; fi
if [ -f "$HOME/.bashrc" ]; then . "$HOME/.bashrc"; fi
__nearmc_prompt() { local s=$?; printf '\033]6973;%s;%s\007' "$s" "$PWD"; return $s; }
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(__nearmc_prompt "${PROMPT_COMMAND[@]}")
else
    PROMPT_COMMAND="__nearmc_prompt${PROMPT_COMMAND:+; $PROMPT_COMMAND}"
fi
# nearmc's own commands (cd to the panel) start with a space: keep them out of the history.
HISTCONTROL="ignorespace${HISTCONTROL:+:$HISTCONTROL}"
"#;

/// zsh reads `.zshenv` and `.zshrc` from `$ZDOTDIR`: ours point back to the
/// user's and add the hook at the end.
const ZSHENV: &str = r"# nearmc
__nearmc_hooks=$ZDOTDIR
ZDOTDIR=${NEARMC_ZDOTDIR:-$HOME}
[[ -f $ZDOTDIR/.zshenv ]] && source $ZDOTDIR/.zshenv
ZDOTDIR=$__nearmc_hooks
";

const ZSHRC: &str = r#"# nearmc
ZDOTDIR=${NEARMC_ZDOTDIR:-$HOME}
unset NEARMC_ZDOTDIR __nearmc_hooks
[[ -f $ZDOTDIR/.zshrc ]] && source $ZDOTDIR/.zshrc
__nearmc_prompt() { local s=$?; printf '\033]6973;%s;%s\007' "$s" "$PWD"; return $s }
precmd_functions=(__nearmc_prompt $precmd_functions)
setopt HIST_IGNORE_SPACE
"#;

/// PowerShell (7 and Windows PowerShell 5): the user's profile has run by
/// now; the hook wraps whatever prompt it set. `$?` must be read first.
/// Passed as `-EncodedCommand`, which no execution policy blocks. Output
/// in UTF-8: the console code page (437 in English Windows) would turn
/// other letters of the folder in the marker into `?` or their look-alikes.
const POWERSHELL: &str = r#"[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$OutputEncoding = [Console]::OutputEncoding
$global:__nearmc_prompt = $function:prompt
function global:prompt {
    $s = if ($?) { 0 } elseif ($global:LASTEXITCODE) { $global:LASTEXITCODE } else { 1 }
    $d = $executionContext.SessionState.Path.CurrentFileSystemLocation.ProviderPath
    [Console]::Write("$([char]27)]6973;$s;$d$([char]7)")
    & $global:__nearmc_prompt
}
"#;

/// cmd: the marker is part of the prompt itself (`$E` escape, `$P` path).
/// cmd has no status of the last command there.
const CMD_PROMPT: &str = r"$E]6973;0;$P$E\$P$G";

/// How to start a hooked shell.
pub(crate) struct Launch {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Shells nearmc knows how to hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Bash,
    Zsh,
    /// `pwsh` (PowerShell 7) or `powershell` (Windows PowerShell 5).
    PowerShell,
    Cmd,
}

impl ShellKind {
    /// By the program's file name (`/usr/bin/bash`, `zsh-5.9`…).
    #[must_use]
    pub fn of(program: &Path) -> Option<Self> {
        // Either separator: a Windows path is a Windows path on any system.
        let name = program.to_str()?.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        if name == "bash" || name.starts_with("bash-") {
            Some(Self::Bash)
        } else if name == "zsh" || name.starts_with("zsh-") {
            Some(Self::Zsh)
        } else if name == "pwsh" || name == "powershell" {
            Some(Self::PowerShell)
        } else if name == "cmd" {
            Some(Self::Cmd)
        } else {
            None
        }
    }

    /// Writes the start-up files into `dir`; returns the arguments and
    /// environment the shell needs to use them.
    pub(crate) fn install(self, dir: &Path) -> std::io::Result<Launch> {
        let dir_text = dir.to_string_lossy().into_owned();
        match self {
            Self::Bash => {
                let rc = dir.join("bashrc");
                std::fs::write(&rc, BASH)?;
                Ok(Launch {
                    args: vec!["--rcfile".into(), rc.to_string_lossy().into_owned(), "-i".into()],
                    env: Vec::new(),
                })
            }
            Self::Zsh => {
                std::fs::write(dir.join(".zshenv"), ZSHENV)?;
                std::fs::write(dir.join(".zshrc"), ZSHRC)?;
                let user = std::env::var("ZDOTDIR").unwrap_or_default();
                Ok(Launch {
                    args: vec!["-i".into()],
                    env: vec![("ZDOTDIR".into(), dir_text), ("NEARMC_ZDOTDIR".into(), user)],
                })
            }
            Self::PowerShell => Ok(Launch {
                args: vec!["-NoLogo".into(), "-NoExit".into(), "-EncodedCommand".into(), encoded_command(POWERSHELL)],
                env: Vec::new(),
            }),
            Self::Cmd => Ok(Launch { args: Vec::new(), env: vec![("PROMPT".into(), CMD_PROMPT.into())] }),
        }
    }

    /// `cd` to `dir`; a leading space keeps it out of bash's and zsh's history.
    #[must_use]
    pub fn cd_command(self, dir: &str) -> String {
        match self {
            Self::Bash | Self::Zsh => format!(" cd -- {}", crate::quote(dir)),
            Self::PowerShell => format!(" Set-Location -LiteralPath {}", self.quote(dir)),
            // `/d` changes the drive too.
            Self::Cmd => format!("cd /d {}", self.quote(dir)),
        }
    }

    /// `text` as one argument on this shell's command line.
    #[must_use]
    pub fn quote(self, text: &str) -> String {
        match self {
            Self::Bash | Self::Zsh => crate::quote(text),
            Self::PowerShell => format!("'{}'", text.replace('\'', "''")),
            // Windows file names cannot contain `"`.
            Self::Cmd => format!("\"{text}\""),
        }
    }

    /// Keys that clear a half-typed line: end of line, then erase to its
    /// start. Emacs keys in bash and zsh; End and Ctrl+Home in PowerShell
    /// and cmd (Escape would do, but `ConPTY` reads Escape and the next
    /// letter as Alt+letter).
    #[must_use]
    pub const fn clear_line(self) -> &'static str {
        match self {
            Self::Bash | Self::Zsh => "\x05\x15",
            Self::PowerShell | Self::Cmd => "\x1b[F\x1b[1;5H",
        }
    }
}

/// PowerShell's `-EncodedCommand`: base64 of UTF-16LE.
fn encoded_command(script: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shells_by_name() {
        assert_eq!(ShellKind::of(Path::new("/bin/bash")), Some(ShellKind::Bash));
        assert_eq!(ShellKind::of(Path::new("/usr/local/bin/zsh-5.9")), Some(ShellKind::Zsh));
        assert_eq!(ShellKind::of(Path::new("/usr/bin/fish")), None);
        assert_eq!(ShellKind::of(Path::new("/bin/sh")), None);
        assert_eq!(ShellKind::of(Path::new(r"C:\Program Files\PowerShell\7\pwsh.exe")), Some(ShellKind::PowerShell));
        assert_eq!(ShellKind::of(Path::new("PowerShell.EXE")), Some(ShellKind::PowerShell));
        assert_eq!(ShellKind::of(Path::new(r"C:\Windows\system32\cmd.exe")), Some(ShellKind::Cmd));
    }

    #[test]
    fn commands_for_each_shell() {
        assert_eq!(ShellKind::Bash.cd_command("it's"), r" cd -- 'it'\''s'");
        assert_eq!(ShellKind::PowerShell.cd_command(r"C:\it's"), r" Set-Location -LiteralPath 'C:\it''s'");
        assert_eq!(ShellKind::Cmd.cd_command(r"D:\a b"), r#"cd /d "D:\a b""#);
        // "hi" in UTF-16LE: 68 00 69 00.
        assert_eq!(encoded_command("hi"), "aABpAA==");
        assert_eq!(encoded_command("a"), "YQA=");
    }
}
