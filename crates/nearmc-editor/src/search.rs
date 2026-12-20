//! Search and replace in the editor: plain text or a regular expression.

pub use regex::Regex;

/// What to look for.
#[allow(clippy::struct_excessive_bools, reason = "search options")]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_words: bool,
    /// `text` is a regular expression.
    pub regex: bool,
    pub backward: bool,
}

impl Query {
    /// The query as a regular expression.
    ///
    /// # Errors
    /// When `text` is not a valid regular expression.
    pub fn regex(&self) -> Result<Regex, String> {
        let body = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        let body = if self.whole_words { format!(r"\b(?:{body})\b") } else { body };
        regex::RegexBuilder::new(&body)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .build()
            .map_err(|err| err.to_string())
    }

    /// The text replacing `found`: `replacement` itself, or with `$1` and
    /// `${name}` filled in for a regular expression.
    ///
    /// # Errors
    /// When `text` is not a valid regular expression.
    pub fn expand(&self, found: &str, replacement: &str) -> Result<String, String> {
        if !self.regex {
            return Ok(replacement.to_string());
        }
        let regex = self.regex()?;
        let mut out = String::new();
        match regex.captures(found) {
            Some(caps) => caps.expand(replacement, &mut out),
            None => out.push_str(replacement),
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_escaped() {
        let query = Query { text: "a.b".into(), ..Query::default() };
        let regex = query.regex().unwrap();
        assert!(regex.is_match("A.B"));
        assert!(!regex.is_match("axb"));
    }

    #[test]
    fn whole_words_and_case() {
        let query = Query { text: "kot".into(), whole_words: true, case_sensitive: true, ..Query::default() };
        let regex = query.regex().unwrap();
        assert!(regex.is_match("a kot b"));
        assert!(!regex.is_match("koty"));
        assert!(!regex.is_match("Kot"));
    }

    #[test]
    fn groups_in_the_replacement() {
        let query = Query { text: r"(\w+)=(\w+)".into(), regex: true, ..Query::default() };
        assert_eq!(query.expand("a=b", "$2=$1").unwrap(), "b=a");
        assert!(Query { text: "(".into(), regex: true, ..Query::default() }.regex().is_err());
    }
}
