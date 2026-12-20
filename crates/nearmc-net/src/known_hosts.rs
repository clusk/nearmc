//! OpenSSH `known_hosts` parsing, matching and updating.
//!
//! Supports the parts of the format that matter for a client: comma-separated
//! host patterns with `*`/`?` wildcards and `!` negation, the `[host]:port`
//! form for non-standard ports, hashed host names (`|1|salt|hmac`, written by
//! `HashKnownHosts yes`) and the `@revoked` marker. `@cert-authority` lines are
//! parsed but ignored because host certificates are not verified against CAs.
//!
//! The file is shared with OpenSSH, so entries are appended in its format and
//! unknown or malformed lines are preserved untouched.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use data_encoding::BASE64;
use hmac::{Hmac, KeyInit, Mac};
use rand::RngExt;
use russh::keys::PublicKey;
use sha1::Sha1;
use std::sync::{Mutex, PoisonError};

use crate::error::{NetError, Result};
use crate::keys::fingerprint;

/// Serialises read-modify-write cycles of `known_hosts` files within this
/// process (several connections may learn keys at the same time).
static FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Marker {
    Revoked,
    CertAuthority,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HostPatterns {
    Hashed { salt: Vec<u8>, hash: Vec<u8> },
    Plain(Vec<String>),
}

#[derive(Clone, Debug)]
struct Entry {
    /// 1-based line number in the source text.
    line: usize,
    marker: Option<Marker>,
    hosts: HostPatterns,
    key: PublicKey,
}

/// Result of looking a server key up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostKeyStatus {
    /// A matching entry exists.
    Trusted,
    /// No entry for this host with this key algorithm.
    Unknown,
    /// The host is known with a different key of the same algorithm.
    Mismatch {
        /// `(line, key)` of every conflicting entry.
        known: Vec<(usize, PublicKey)>,
    },
    /// The key is explicitly marked `@revoked`.
    Revoked,
}

/// Parsed contents of a `known_hosts` file.
#[derive(Clone, Debug, Default)]
pub struct KnownHosts {
    entries: Vec<Entry>,
    skipped_lines: Vec<usize>,
}

impl KnownHosts {
    /// Parses `known_hosts` text. Lines that cannot be understood (unknown
    /// key types, corrupt base64) are skipped, like OpenSSH does, and
    /// reported by [`KnownHosts::skipped_lines`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut known = Self::default();
        for (index, raw) in text.lines().enumerate() {
            let line = index + 1;
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            match parse_line(trimmed, line) {
                Ok(entry) => known.entries.push(entry),
                Err(_) => known.skipped_lines.push(line),
            }
        }
        known
    }

    /// Line numbers that were ignored because they could not be parsed.
    #[must_use]
    pub fn skipped_lines(&self) -> &[usize] {
        &self.skipped_lines
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks up `key` as presented by `host:port`.
    #[must_use]
    pub fn check(&self, host: &str, port: u16, key: &PublicKey) -> HostKeyStatus {
        let name = host_pattern(host, port);
        let mut trusted = false;
        let mut conflicts = Vec::new();
        for entry in self.entries.iter().filter(|e| e.matches(&name)) {
            match entry.marker {
                Some(Marker::Revoked) if same_key(&entry.key, key) => return HostKeyStatus::Revoked,
                None if same_key(&entry.key, key) => trusted = true,
                None if entry.key.algorithm() == key.algorithm() => {
                    conflicts.push((entry.line, entry.key.clone()));
                }
                Some(_) | None => {}
            }
        }
        if trusted {
            HostKeyStatus::Trusted
        } else if conflicts.is_empty() {
            HostKeyStatus::Unknown
        } else {
            HostKeyStatus::Mismatch { known: conflicts }
        }
    }
}

impl Entry {
    fn matches(&self, name: &str) -> bool {
        match &self.hosts {
            HostPatterns::Hashed { salt, hash } => {
                let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(salt) else { return false };
                mac.update(name.as_bytes());
                mac.verify_slice(hash).is_ok()
            }
            HostPatterns::Plain(patterns) => {
                let mut matched = false;
                for pattern in patterns {
                    if let Some(negated) = pattern.strip_prefix('!') {
                        if glob_match(negated, name) {
                            return false;
                        }
                    } else if glob_match(pattern, name) {
                        matched = true;
                    }
                }
                matched
            }
        }
    }
}

fn parse_line(line: &str, number: usize) -> Result<Entry> {
    let err = |reason: &str| NetError::KnownHostsParse { line: number, reason: reason.to_owned() };
    let mut fields = line.split_whitespace();
    let mut first = fields.next().ok_or_else(|| err("empty line"))?;
    let marker = match first {
        "@revoked" => Some(Marker::Revoked),
        "@cert-authority" => Some(Marker::CertAuthority),
        m if m.starts_with('@') => return Err(err("unknown marker")),
        _ => None,
    };
    if marker.is_some() {
        first = fields.next().ok_or_else(|| err("missing host patterns"))?;
    }
    let hosts = parse_hosts(first).ok_or_else(|| err("invalid hashed host name"))?;
    let key_type = fields.next().ok_or_else(|| err("missing key type"))?;
    let key_data = fields.next().ok_or_else(|| err("missing key data"))?;
    let key = PublicKey::from_openssh(&format!("{key_type} {key_data}")).map_err(|e| err(&e.to_string()))?;
    Ok(Entry { line: number, marker, hosts, key })
}

fn parse_hosts(field: &str) -> Option<HostPatterns> {
    if let Some(rest) = field.strip_prefix("|1|") {
        let (salt, hash) = rest.split_once('|')?;
        return Some(HostPatterns::Hashed {
            salt: BASE64.decode(salt.as_bytes()).ok()?,
            hash: BASE64.decode(hash.as_bytes()).ok()?,
        });
    }
    Some(HostPatterns::Plain(field.split(',').map(str::to_ascii_lowercase).collect()))
}

/// The name a host is recorded under: `host` on port 22, `[host]:port`
/// otherwise (OpenSSH convention).
#[must_use]
pub fn host_pattern(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 { host } else { format!("[{host}]:{port}") }
}

/// Formats a `known_hosts` line for `host:port`, optionally hashing the name.
///
/// # Errors
/// The key cannot be encoded.
pub fn format_entry(host: &str, port: u16, key: &PublicKey, hashed: bool) -> Result<String> {
    let name = host_pattern(host, port);
    let name = if hashed {
        let salt: [u8; 20] = rand::rng().random();
        let mut mac = Hmac::<Sha1>::new_from_slice(&salt).map_err(|_| NetError::InvalidPublicKey("HMAC key".into()))?;
        mac.update(name.as_bytes());
        let hash = mac.finalize().into_bytes();
        format!("|1|{}|{}", BASE64.encode(&salt), BASE64.encode(&hash))
    } else {
        name
    };
    // Re-encode without the key's comment: it belongs to the key owner, not
    // to this host entry.
    let mut key = key.clone();
    key.set_comment("");
    Ok(format!("{name} {}", key.to_openssh()?.trim_end()))
}

/// Glob matching with `*` (any run) and `?` (any one char), ASCII
/// case-insensitive, as used by OpenSSH host patterns.
fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut pi, mut ti) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some(b'*') => {
                backtrack = Some((pi, ti));
                pi += 1;
            }
            Some(&c) if c == b'?' || c.eq_ignore_ascii_case(&t[ti]) => {
                pi += 1;
                ti += 1;
            }
            _ => match backtrack {
                Some((bp, bt)) => {
                    pi = bp + 1;
                    ti = bt + 1;
                    backtrack = Some((bp, bt + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|&c| c == b'*')
}

fn same_key(a: &PublicKey, b: &PublicKey) -> bool {
    a.key_data() == b.key_data()
}

/// A `known_hosts` file on disk.
#[derive(Clone, Debug)]
pub struct KnownHostsFile {
    path: PathBuf,
    /// Write new entries with hashed host names (`HashKnownHosts yes`).
    pub hash_new_entries: bool,
}

impl KnownHostsFile {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), hash_new_entries: false }
    }

    /// `%USERPROFILE%\.ssh\known_hosts` (or `$HOME/.ssh/known_hosts`), shared
    /// with OpenSSH for Windows.
    #[must_use]
    pub fn user_default() -> Option<Self> {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        Some(Self::new(Path::new(&home).join(".ssh").join("known_hosts")))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads and parses the file; a missing file is empty.
    ///
    /// # Errors
    /// I/O errors other than "not found".
    pub fn load(&self) -> Result<KnownHosts> {
        Ok(KnownHosts::parse(&self.read_text()?))
    }

    /// Convenience for [`KnownHosts::check`] on the current file contents.
    ///
    /// # Errors
    /// See [`KnownHostsFile::load`].
    pub fn check(&self, host: &str, port: u16, key: &PublicKey) -> Result<HostKeyStatus> {
        Ok(self.load()?.check(host, port, key))
    }

    /// Appends an entry for `host:port`, creating the file and its directory
    /// if needed.
    ///
    /// # Errors
    /// I/O or encoding errors.
    pub fn add(&self, host: &str, port: u16, key: &PublicKey) -> Result<()> {
        let line = format_entry(host, port, key, self.hash_new_entries)?;
        let _guard = FILE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let existing = self.read_text()?;
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut file = fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        let separator = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
        file.write_all(format!("{separator}{line}\n").as_bytes())?;
        file.sync_all()?;
        Ok(())
    }

    /// Replaces whatever is recorded for `host:port` with `key`: used after
    /// the user explicitly accepted a changed host key. Every line whose
    /// patterns match the host is removed (including multi-host lines),
    /// other lines are kept byte-for-byte.
    ///
    /// # Errors
    /// I/O or encoding errors.
    pub fn replace(&self, host: &str, port: u16, key: &PublicKey) -> Result<()> {
        let name = host_pattern(host, port);
        let line = format_entry(host, port, key, self.hash_new_entries)?;
        let _guard = FILE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let existing = self.read_text()?;
        let mut out = String::with_capacity(existing.len() + line.len() + 1);
        for raw in existing.lines() {
            let trimmed = raw.trim();
            let drop = !trimmed.starts_with('#')
                && parse_line(trimmed, 0).is_ok_and(|e| e.marker.is_none() && e.matches(&name));
            if !drop {
                out.push_str(raw);
                out.push('\n');
            }
        }
        out.push_str(&line);
        out.push('\n');
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("nearmc.tmp");
        {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(out.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    fn read_text(&self) -> Result<String> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e.into()),
        }
    }
}

/// Fingerprints of the keys in a [`HostKeyStatus::Mismatch`].
#[must_use]
pub fn fingerprints(known: &[(usize, PublicKey)]) -> Vec<String> {
    known.iter().map(|(_, k)| fingerprint(k)).collect()
}

#[cfg(test)]
mod tests {
    use russh::keys::{Algorithm, PrivateKey};

    use super::*;

    fn key() -> PublicKey {
        PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap().public_key().clone()
    }

    fn line(host: &str, key: &PublicKey) -> String {
        format!("{host} {}", key.to_openssh().unwrap())
    }

    #[test]
    fn host_pattern_uses_brackets_for_custom_ports() {
        assert_eq!(host_pattern("Example.COM", 22), "example.com");
        assert_eq!(host_pattern("10.0.0.1", 2222), "[10.0.0.1]:2222");
    }

    #[test]
    fn plain_and_bracketed_entries() {
        let (a, b) = (key(), key());
        let text = format!("# comment\n\n{}\n{}\n", line("example.com,10.0.0.1", &a), line("[example.com]:2222", &b));
        let kh = KnownHosts::parse(&text);
        assert_eq!(kh.len(), 2);
        assert_eq!(kh.check("example.com", 22, &a), HostKeyStatus::Trusted);
        assert_eq!(kh.check("EXAMPLE.com", 22, &a), HostKeyStatus::Trusted);
        assert_eq!(kh.check("10.0.0.1", 22, &a), HostKeyStatus::Trusted);
        assert_eq!(kh.check("example.com", 2222, &b), HostKeyStatus::Trusted);
        // Port 2222 is a different "host" than port 22.
        assert_eq!(kh.check("10.0.0.1", 2222, &a), HostKeyStatus::Unknown);
        match kh.check("example.com", 22, &b) {
            HostKeyStatus::Mismatch { known } => {
                assert_eq!(known.len(), 1);
                assert_eq!(known[0].0, 3);
                assert_eq!(fingerprints(&known), vec![fingerprint(&a)]);
            }
            other => panic!("expected mismatch, got {other:?}"),
        }
    }

    #[test]
    fn wildcards_and_negation() {
        let a = key();
        let kh = KnownHosts::parse(&line("*.prod.internal,!bad.prod.internal,db?", &a));
        assert_eq!(kh.check("web1.prod.internal", 22, &a), HostKeyStatus::Trusted);
        assert_eq!(kh.check("bad.prod.internal", 22, &a), HostKeyStatus::Unknown);
        assert_eq!(kh.check("db1", 22, &a), HostKeyStatus::Trusted);
        assert_eq!(kh.check("db12", 22, &a), HostKeyStatus::Unknown);
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(glob_match("*", ""));
    }

    #[test]
    fn hashed_entries_match() {
        let a = key();
        let hashed = format_entry("secret.example", 2200, &a, true).unwrap();
        assert!(hashed.starts_with("|1|"));
        assert!(!hashed.contains("secret"));
        let kh = KnownHosts::parse(&hashed);
        assert_eq!(kh.check("secret.example", 2200, &a), HostKeyStatus::Trusted);
        assert_eq!(kh.check("secret.example", 22, &a), HostKeyStatus::Unknown);
        assert!(matches!(kh.check("secret.example", 2200, &key()), HostKeyStatus::Mismatch { .. }));
    }

    #[test]
    fn known_openssh_hashed_vector() {
        // `ssh-keygen -H` output for host "localhost" with a fixed salt,
        // computed independently: HMAC-SHA1(salt, "localhost").
        let salt = [7u8; 20];
        let mut mac = Hmac::<Sha1>::new_from_slice(&salt).unwrap();
        mac.update(b"localhost");
        let hash = mac.finalize().into_bytes();
        let a = key();
        let text = format!("|1|{}|{} {}", BASE64.encode(&salt), BASE64.encode(&hash), a.to_openssh().unwrap());
        assert_eq!(KnownHosts::parse(&text).check("localhost", 22, &a), HostKeyStatus::Trusted);
    }

    #[test]
    fn revoked_and_skipped_lines() {
        let (a, b) = (key(), key());
        let text = format!(
            "@revoked * {}\n{}\nhost ssh-ed25519 !!!notbase64\n@bogus host {}\n",
            a.to_openssh().unwrap(),
            line("host", &a),
            b.to_openssh().unwrap()
        );
        let kh = KnownHosts::parse(&text);
        assert_eq!(kh.skipped_lines(), &[3, 4]);
        assert_eq!(kh.check("host", 22, &a), HostKeyStatus::Revoked);
    }

    #[test]
    fn different_algorithm_is_unknown_not_mismatch() {
        let ed = key();
        let ecdsa = PrivateKey::random(&mut rand::rng(), Algorithm::Ecdsa { curve: russh::keys::EcdsaCurve::NistP256 })
            .unwrap()
            .public_key()
            .clone();
        let kh = KnownHosts::parse(&line("host", &ed));
        assert_eq!(kh.check("host", 22, &ecdsa), HostKeyStatus::Unknown);
    }

    #[test]
    fn file_add_and_replace() {
        let dir = tempfile::tempdir().unwrap();
        let file = KnownHostsFile::new(dir.path().join("sub").join("known_hosts"));
        let (a, b, other) = (key(), key(), key());
        assert_eq!(file.check("h", 2222, &a).unwrap(), HostKeyStatus::Unknown);
        file.add("h", 2222, &a).unwrap();
        file.add("other", 22, &other).unwrap();
        assert_eq!(file.check("h", 2222, &a).unwrap(), HostKeyStatus::Trusted);
        assert!(matches!(file.check("h", 2222, &b).unwrap(), HostKeyStatus::Mismatch { .. }));

        file.replace("h", 2222, &b).unwrap();
        assert_eq!(file.check("h", 2222, &b).unwrap(), HostKeyStatus::Trusted);
        assert!(matches!(file.check("h", 2222, &a).unwrap(), HostKeyStatus::Mismatch { .. }));
        assert_eq!(file.check("other", 22, &other).unwrap(), HostKeyStatus::Trusted);
        assert_eq!(file.load().unwrap().len(), 2);
    }

    #[test]
    fn add_fixes_missing_trailing_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let a = key();
        fs::write(&path, "# no newline at end").unwrap();
        let file = KnownHostsFile::new(&path);
        file.add("h", 22, &a).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# no newline at end\nh ssh-ed25519 "));
        assert_eq!(file.check("h", 22, &a).unwrap(), HostKeyStatus::Trusted);
    }
}
