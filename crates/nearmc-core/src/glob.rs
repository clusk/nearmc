//! Wildcard masks (`*`, `?`) for selection, filters, highlighting and
//! quick search.
//!
//! Mask lists use FAR's syntax: masks separated by `,` or `;`, and an
//! optional `|` after which come exclusions: `*.rs,*.toml|build.rs`.

/// Case-insensitive match of the whole `text` against `pattern`, where `*`
/// matches any run of characters and `?` exactly one.
#[must_use]
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p = lower_chars(pattern);
    let t = lower_chars(text);
    match_chars(&p, &t)
}

fn lower_chars(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

/// [`wildcard_match`] on already lower-cased characters.
fn match_chars(p: &[char], t: &[char]) -> bool {
    let (mut pi, mut ti) = (0, 0);
    // Position of the last `*` and the text index it is currently matched up to.
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// A compiled mask list (see the module docs), cheap to test many names
/// against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaskSet {
    include: Vec<Vec<char>>,
    exclude: Vec<Vec<char>>,
    /// `*.*` or `*` among the inclusions.
    include_all: bool,
}

impl MaskSet {
    #[must_use]
    pub fn new(masks: &str) -> Self {
        let (include, exclude) = masks.split_once('|').unwrap_or((masks, ""));
        let split = |text: &str| -> Vec<Vec<char>> {
            text.split([',', ';']).map(str::trim).filter(|m| !m.is_empty()).map(lower_chars).collect()
        };
        let mut include = split(include);
        // FAR treats `*.*` as "everything", including names without a dot.
        let include_all = include.iter().any(|m| m.iter().collect::<String>() == "*.*" || m == &['*']);
        if include_all {
            include.clear();
        }
        Self { include, exclude: split(exclude), include_all }
    }

    /// Matches everything (no masks at all).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }

    #[must_use]
    pub fn matches(&self, name: &str) -> bool {
        if self.is_empty() {
            return true;
        }
        let text = lower_chars(name);
        let included =
            self.include_all || self.include.is_empty() || self.include.iter().any(|m| match_chars(m, &text));
        included && !self.exclude.iter().any(|m| match_chars(m, &text))
    }
}

/// Matches `name` against a mask list such as `*.rs,*.toml;Makefile|*.bak`.
/// An empty mask list matches everything.
#[must_use]
pub fn mask_match(masks: &str, name: &str) -> bool {
    MaskSet::new(masks).matches(name)
}

/// Quick-search test: does `name` start with `pattern` (wildcards allowed)?
#[must_use]
pub fn prefix_match(pattern: &str, name: &str) -> bool {
    Prefix::new(pattern).matches(name)
}

/// A compiled quick-search pattern, for testing many names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefix(Vec<char>);

impl Prefix {
    #[must_use]
    pub fn new(pattern: &str) -> Self {
        let mut chars = lower_chars(pattern);
        chars.push('*');
        Self(chars)
    }

    #[must_use]
    pub fn matches(&self, name: &str) -> bool {
        match_chars(&self.0, &lower_chars(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.rs", "main.RS"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(!wildcard_match("a?c", "ac"));
        assert!(wildcard_match("*a*b*", "xxaxxbxx"));
        assert!(!wildcard_match("*.rs", "main.rsx"));
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("Č*", "čtení.txt"));
    }

    #[test]
    fn masks() {
        assert!(mask_match("*.rs, *.toml", "Cargo.toml"));
        assert!(!mask_match("*.rs;*.toml", "README.md"));
        assert!(mask_match("*.*", "Makefile"));
        assert!(mask_match("", "anything"));
    }

    #[test]
    fn exclusions() {
        assert!(mask_match("*.rs|build.rs", "main.rs"));
        assert!(!mask_match("*.rs|build.rs", "build.rs"));
        // Only exclusions: everything else matches.
        assert!(mask_match("|*.o,*.tmp", "main.c"));
        assert!(!mask_match("|*.o,*.tmp", "main.O"));
        assert!(!mask_match("*.*|*.bak", "x.bak"));
        assert!(MaskSet::new(" ").is_empty());
    }

    #[test]
    fn prefixes() {
        assert!(prefix_match("car", "Cargo.toml"));
        assert!(prefix_match("c*t", "Cargo.toml"));
        assert!(!prefix_match("x", "Cargo.toml"));
    }
}
