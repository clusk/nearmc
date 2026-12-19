//! Wildcard masks (`*`, `?`) for selection and quick search.

/// Case-insensitive match of the whole `text` against `pattern`, where `*`
/// matches any run of characters and `?` exactly one.
#[must_use]
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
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

/// Matches `name` against a mask list such as `*.rs,*.toml;Makefile`
/// (separated by `,` or `;`). An empty mask matches everything.
#[must_use]
pub fn mask_match(masks: &str, name: &str) -> bool {
    let mut any = false;
    for mask in masks.split([',', ';']).map(str::trim).filter(|m| !m.is_empty()) {
        any = true;
        // FAR treats `*.*` as "everything", including names without a dot.
        if mask == "*.*" || wildcard_match(mask, name) {
            return true;
        }
    }
    !any
}

/// Quick-search test: does `name` start with `pattern` (wildcards allowed)?
#[must_use]
pub fn prefix_match(pattern: &str, name: &str) -> bool {
    let mut full = String::with_capacity(pattern.len() + 1);
    full.push_str(pattern);
    full.push('*');
    wildcard_match(&full, name)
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
    fn prefixes() {
        assert!(prefix_match("car", "Cargo.toml"));
        assert!(prefix_match("c*t", "Cargo.toml"));
        assert!(!prefix_match("x", "Cargo.toml"));
    }
}
