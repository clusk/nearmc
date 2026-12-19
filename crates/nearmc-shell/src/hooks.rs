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
}

impl ShellKind {
    /// By the program's file name (`/usr/bin/bash`, `zsh-5.9`…).
    #[must_use]
    pub fn of(program: &Path) -> Option<Self> {
        let name = program.file_name()?.to_str()?;
        if name == "bash" || name.starts_with("bash-") {
            Some(Self::Bash)
        } else if name == "zsh" || name.starts_with("zsh-") {
            Some(Self::Zsh)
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
        }
    }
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
    }
}
