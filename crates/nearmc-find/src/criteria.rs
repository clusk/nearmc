//! What to look for, and reading sizes and dates as people type them.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use nearmc_core::tf;
use nearmc_viewer::{Encoding, Query};

/// Which files a search reports.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools, reason = "the check boxes of the search dialog")]
pub struct Criteria {
    /// Where the search starts.
    pub root: PathBuf,
    /// FAR masks for names (`*.rs,*.toml|build.rs`); empty is everything.
    pub masks: String,
    pub content: Option<ContentQuery>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Modified at this time or later.
    pub newer_than: Option<SystemTime>,
    /// Modified at this time or earlier.
    pub older_than: Option<SystemTime>,
    /// Into subdirectories too.
    pub recursive: bool,
    /// Skip what `.gitignore`, `.ignore` and git's excludes leave out.
    pub gitignore: bool,
    /// Hidden files and directories too.
    pub hidden: bool,
    pub follow_links: bool,
    /// Report directories whose names match (without a content query).
    pub dirs: bool,
}

impl Criteria {
    /// Everything under `root`.
    #[must_use]
    pub const fn new(root: PathBuf) -> Self {
        Self {
            root,
            masks: String::new(),
            content: None,
            min_size: None,
            max_size: None,
            newer_than: None,
            older_than: None,
            recursive: true,
            gitignore: false,
            hidden: true,
            follow_links: false,
            dirs: false,
        }
    }
}

/// Text in files.
#[derive(Clone, Debug)]
pub struct ContentQuery {
    /// The text (or hex bytes) and how to compare; `backward` is ignored.
    pub query: Query,
    /// `query.text` is a regular expression.
    pub regex: bool,
    pub encodings: Encodings,
}

/// Which encodings the text is looked for in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encodings {
    /// The one each file seems to be in.
    Auto,
    /// Every encoding nearmc knows (slower).
    All,
    One(Encoding),
}

/// A size such as `10K`, `1.5 MB`, `2G` or `4096` (bytes); empty is none.
///
/// # Errors
/// A message for the user when it is not a size.
pub fn parse_size(text: &str) -> Result<Option<u64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let lower = text.to_lowercase().replace(',', ".");
    let split = lower.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(lower.len());
    let (number, unit) = lower.split_at(split);
    let unit = unit.trim().trim_end_matches('b');
    let factor: u64 = match unit {
        "" => 1,
        "k" | "ki" => 1 << 10,
        "m" | "mi" => 1 << 20,
        "g" | "gi" => 1 << 30,
        "t" | "ti" => 1 << 40,
        _ => return Err(not_a_size(text)),
    };
    let value: f64 = number.parse().map_err(|_| not_a_size(text))?;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "sizes typed by hand are far from the limits"
    )]
    let bytes = (value * factor as f64).round() as u64;
    Ok(Some(bytes))
}

fn not_a_size(text: &str) -> String {
    tf!("„{text}“ není velikost (zkuste 100, 10K, 5M nebo 1G)", "“{text}” is not a size (try 100, 10K, 5M or 1G)")
}

/// A time such as `2026-12-01`, `1.12.2026 14:30`, `dnes`, `včera`, or an
/// age such as `7d`, `12h`, `30min` or `2w` (that long ago); empty is none.
/// A bare date means its start, or its end with `end_of_day` (so that "to
/// 1.12." includes that day).
///
/// # Errors
/// A message for the user when it is not a time.
pub fn parse_time(text: &str, end_of_day: bool, now: SystemTime) -> Result<Option<SystemTime>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let bad = || {
        tf!(
            "„{text}“ není datum (zkuste 2026-12-01, 1.12.2026, dnes, 7d nebo 12h)",
            "“{text}” is not a date (try 2026-12-01, 1.12.2026, today, 7d or 12h)"
        )
    };
    let lower = text.to_lowercase();
    if let Some(age) = parse_age(&lower) {
        return Ok(Some(now.checked_sub(age).unwrap_or(SystemTime::UNIX_EPOCH)));
    }
    let today = chrono::DateTime::<Local>::from(now).date_naive();
    let day = match lower.as_str() {
        "dnes" | "today" => Some(today),
        "včera" | "vcera" | "yesterday" => today.pred_opt(),
        _ => None,
    };
    let moment = if let Some(day) = day {
        day_bound(day, end_of_day)
    } else if let Some(at) = ["%Y-%m-%d %H:%M", "%d.%m.%Y %H:%M", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(text, f).ok())
    {
        at
    } else {
        let day = ["%Y-%m-%d", "%d.%m.%Y", "%d. %m. %Y"]
            .iter()
            .find_map(|f| NaiveDate::parse_from_str(text, f).ok())
            .ok_or_else(bad)?;
        day_bound(day, end_of_day)
    };
    let local = Local.from_local_datetime(&moment).earliest().ok_or_else(bad)?;
    Ok(Some(SystemTime::from(local)))
}

fn day_bound(day: NaiveDate, end: bool) -> NaiveDateTime {
    let time = if end { NaiveTime::from_hms_opt(23, 59, 59) } else { Some(NaiveTime::MIN) };
    day.and_time(time.unwrap_or(NaiveTime::MIN))
}

/// `7d`, `12h`, `30min`, `2w`, `90s`.
fn parse_age(text: &str) -> Option<Duration> {
    let split = text.find(|c: char| !c.is_ascii_digit())?;
    let (number, unit) = text.split_at(split);
    let n: u64 = number.parse().ok()?;
    let seconds = match unit.trim() {
        "s" => 1,
        "min" | "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" | "t" => 7 * 86_400,
        _ => return None,
    };
    Some(Duration::from_secs(n.checked_mul(seconds)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size(""), Ok(None));
        assert_eq!(parse_size("4096"), Ok(Some(4096)));
        assert_eq!(parse_size("10K"), Ok(Some(10 * 1024)));
        assert_eq!(parse_size("1,5 MB"), Ok(Some(1536 * 1024)));
        assert_eq!(parse_size("2g"), Ok(Some(2 << 30)));
        assert!(parse_size("10X").is_err());
        assert!(parse_size("velký").is_err());
    }

    #[test]
    fn times() {
        let now = SystemTime::now();
        assert_eq!(parse_time(" ", false, now), Ok(None));
        assert_eq!(parse_time("7d", false, now), Ok(Some(now - Duration::from_hours(168))));
        assert_eq!(parse_time("30min", true, now), Ok(Some(now - Duration::from_mins(30))));
        let start = parse_time("2026-12-01", false, now).unwrap().unwrap();
        let end = parse_time("1.12.2026", true, now).unwrap().unwrap();
        assert_eq!(end.duration_since(start).unwrap(), Duration::from_secs(86_399));
        let today = parse_time("dnes", false, now).unwrap().unwrap();
        assert!(today <= now && now.duration_since(today).unwrap() < Duration::from_hours(24));
        assert!(parse_time("včera", true, now).unwrap().unwrap() < today);
        assert!(parse_time("2026-12-01 14:30", false, now).unwrap().unwrap() > start);
        assert!(parse_time("loni", false, now).is_err());
    }
}
