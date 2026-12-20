//! Czech and English. Every text is written in both languages where it is
//! used, so a translation can never go missing or drift from its original:
//!
//! ```
//! use nearmc_core::{t, tf};
//! let title = t!("Kopírovat", "Copy");
//! let line = tf!("Nelze otevřít {}", "Cannot open {}", "/tmp");
//! ```
//!
//! The language is process-wide, set once at start ([`set_language`]).

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

/// The language of the UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Czech,
    English,
}

/// What the configuration asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageSetting {
    /// From the environment ([`Language::detect`]).
    #[default]
    Auto,
    #[serde(rename = "cs")]
    Czech,
    #[serde(rename = "en")]
    English,
}

impl LanguageSetting {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Czech, Self::English];

    #[must_use]
    pub fn resolve(self) -> Language {
        match self {
            Self::Auto => Language::detect(),
            Self::Czech => Language::Czech,
            Self::English => Language::English,
        }
    }

    /// The name in the menu, always in the language itself.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => crate::t!("Podle systému", "From the system"),
            Self::Czech => "Čeština",
            Self::English => "English",
        }
    }
}

impl Language {
    /// From `LC_ALL`, `LC_MESSAGES` and `LANG` (the first one set): Czech
    /// for `cs` and `sk`, English for any other language. Unset, `C` and
    /// `POSIX` (common in containers and WSL) say nothing: Czech, the
    /// project's home language.
    #[must_use]
    pub fn detect() -> Self {
        let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()));
        Self::from_locale(value.as_deref())
    }

    fn from_locale(value: Option<&str>) -> Self {
        let Some(value) = value else { return Self::Czech };
        let lang = value.split(['_', '.', '@', '-']).next().unwrap_or_default().to_ascii_lowercase();
        match lang.as_str() {
            "" | "c" | "posix" | "cs" | "sk" => Self::Czech,
            _ => Self::English,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Sets the language for the whole process.
pub fn set_language(language: Language) {
    CURRENT.store(u8::from(language == Language::English), Ordering::Relaxed);
}

#[must_use]
pub fn language() -> Language {
    if CURRENT.load(Ordering::Relaxed) == 1 { Language::English } else { Language::Czech }
}

#[must_use]
pub fn is_english() -> bool {
    language() == Language::English
}

/// The text in the current language: `t!("česky", "in English")`.
#[macro_export]
macro_rules! t {
    ($cs:expr, $en:expr $(,)?) => {
        if $crate::i18n::is_english() { $en } else { $cs }
    };
}

/// A formatted text in the current language:
/// `tf!("Smazat {}?", "Delete {}?", name)`. Both templates are checked by
/// `format!`.
#[macro_export]
macro_rules! tf {
    ($cs:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_english() { format!($en $(, $arg)*) } else { format!($cs $(, $arg)*) }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales() {
        let of = |v: Option<&str>| Language::from_locale(v);
        assert_eq!(of(None), Language::Czech);
        assert_eq!(of(Some("C.UTF-8")), Language::Czech);
        assert_eq!(of(Some("cs_CZ.UTF-8")), Language::Czech);
        assert_eq!(of(Some("sk_SK")), Language::Czech);
        assert_eq!(of(Some("en_US.UTF-8")), Language::English);
        assert_eq!(of(Some("de_DE@euro")), Language::English);
    }

    #[test]
    fn macros() {
        // Tests share the process: only Czech here, the default.
        assert_eq!(t!("ano", "yes"), "ano");
        assert_eq!(tf!("{} souborů", "{} files", 3), "3 souborů");
    }
}
