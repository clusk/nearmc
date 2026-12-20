//! The one error type of the crate, with Czech messages for the UI.

use std::fmt;
use std::io;

use nearmc_core::{t, tf};

/// Why connecting or an SFTP request failed.
#[derive(Debug)]
pub enum NetError {
    Io(io::Error),
    Ssh(russh::Error),
    Key(russh::keys::Error),
    Sftp(russh_sftp::client::error::Error),
    /// Connecting or logging in took too long.
    Timeout(&'static str),
    /// The server key differs from the one in `known_hosts`.
    HostKeyChanged {
        host: String,
        port: u16,
        presented: String,
        known: Vec<String>,
        lines: Vec<usize>,
    },
    HostKeyRevoked {
        host: String,
        port: u16,
        fingerprint: String,
    },
    /// The user did not trust an unknown key.
    HostKeyRejected {
        host: String,
        port: u16,
    },
    KnownHostsParse {
        line: usize,
        reason: String,
    },
    InvalidPublicKey(String),
    PassphraseRequired,
    WrongPassphrase,
    /// Nothing the server accepted; what was tried.
    AuthenticationFailed {
        user: String,
        host: String,
        tried: Vec<&'static str>,
    },
    /// The user cancelled a question.
    Cancelled,
    /// The server refused the SFTP subsystem.
    NoSftp,
    SessionClosed,
    /// A destination that cannot be understood.
    BadDestination(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{err}"),
            Self::Ssh(err) => f.write_str(&tf!("chyba SSH: {err}", "SSH error: {err}")),
            Self::Key(err) => f.write_str(&tf!("chyba klíče: {err}", "key error: {err}")),
            Self::Sftp(err) => write!(f, "{}", sftp_message(err)),
            Self::Timeout(what) => f.write_str(&tf!("{what} trvá příliš dlouho", "{what} is taking too long")),
            Self::HostKeyChanged { host, port, presented, known, lines } => f.write_str(&tf!(
                "klíč serveru {host}:{port} se změnil ({presented}, v known_hosts na řádku {} je {}); \
                 může jít o útok, připojení odmítnuto",
                "host key for {host}:{port} has changed ({presented}, known_hosts line {} has {}); \
                 this may be an attack, connection refused",
                lines.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "),
                known.join(", ")
            )),
            Self::HostKeyRevoked { host, port, fingerprint } => f.write_str(&tf!(
                "klíč serveru {host}:{port} ({fingerprint}) je v known_hosts označen jako zneplatněný",
                "host key for {host}:{port} ({fingerprint}) is marked as revoked in known_hosts"
            )),
            Self::HostKeyRejected { host, port } => f.write_str(&tf!(
                "klíči serveru {host}:{port} jste nedůvěřovali",
                "host key for {host}:{port} was rejected"
            )),
            Self::KnownHostsParse { line, reason } => {
                f.write_str(&tf!("known_hosts, řádek {line}: {reason}", "known_hosts, line {line}: {reason}"))
            }
            Self::InvalidPublicKey(line) => {
                f.write_str(&tf!("neplatný veřejný klíč: {line}", "invalid public key: {line}"))
            }
            Self::PassphraseRequired => {
                f.write_str(t!("klíč je zašifrovaný a chybí heslo", "the key is encrypted and no passphrase was given"))
            }
            Self::WrongPassphrase => f.write_str(t!("špatné heslo ke klíči", "wrong key passphrase")),
            Self::AuthenticationFailed { user, host, tried } => {
                let tried = if tried.is_empty() { t!("nic", "nothing").to_string() } else { tried.join(", ") };
                f.write_str(&tf!(
                    "přihlášení {user}@{host} se nepovedlo (zkoušeno: {tried})",
                    "authentication failed for {user}@{host} (tried: {tried})"
                ))
            }
            Self::Cancelled => f.write_str(t!("zrušeno", "cancelled")),
            Self::NoSftp => f.write_str(t!("server nenabízí SFTP", "the server does not offer SFTP")),
            Self::SessionClosed => {
                f.write_str(t!("spojení se serverem skončilo", "the connection to the server was closed"))
            }
            Self::BadDestination(text) => {
                f.write_str(&tf!("nerozumím adrese „{text}“", "cannot understand the address “{text}”"))
            }
        }
    }
}

/// SFTP status codes in words.
fn sftp_message(err: &russh_sftp::client::error::Error) -> String {
    use russh_sftp::client::error::Error as E;
    use russh_sftp::protocol::StatusCode as C;
    match err {
        E::Status(status) => match status.status_code {
            C::NoSuchFile => t!("neexistuje", "does not exist").into(),
            C::PermissionDenied => t!("přístup odepřen", "permission denied").into(),
            C::Failure if !status.error_message.is_empty() => format!("server: {}", status.error_message),
            C::Failure => t!("server operaci odmítl", "the server refused the operation").into(),
            C::OpUnsupported => t!("server to neumí", "the server does not support this").into(),
            C::ConnectionLost | C::NoConnection => {
                t!("spojení se serverem skončilo", "the connection to the server was closed").into()
            }
            _ => format!("server: {}", status.error_message),
        },
        E::Timeout => t!("server neodpovídá", "the server is not responding").into(),
        other => tf!("chyba SFTP: {other}", "SFTP error: {other}"),
    }
}

impl std::error::Error for NetError {}

impl From<io::Error> for NetError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<russh::Error> for NetError {
    fn from(err: russh::Error) -> Self {
        Self::Ssh(err)
    }
}

impl From<russh::keys::Error> for NetError {
    fn from(err: russh::keys::Error) -> Self {
        Self::Key(err)
    }
}

impl From<russh::keys::ssh_key::Error> for NetError {
    fn from(err: russh::keys::ssh_key::Error) -> Self {
        Self::Key(russh::keys::Error::from(err))
    }
}

impl From<russh_sftp::client::error::Error> for NetError {
    fn from(err: russh_sftp::client::error::Error) -> Self {
        Self::Sftp(err)
    }
}

impl From<NetError> for io::Error {
    /// For the file operations, which speak `io::Error`: the kind where it
    /// is known, the Czech text always.
    fn from(err: NetError) -> Self {
        use russh_sftp::protocol::StatusCode as C;
        let kind = match &err {
            NetError::Io(inner) => inner.kind(),
            NetError::Sftp(russh_sftp::client::error::Error::Status(status)) => match status.status_code {
                C::NoSuchFile => io::ErrorKind::NotFound,
                C::PermissionDenied => io::ErrorKind::PermissionDenied,
                C::OpUnsupported => io::ErrorKind::Unsupported,
                _ => io::ErrorKind::Other,
            },
            NetError::Cancelled => io::ErrorKind::Interrupted,
            _ => io::ErrorKind::Other,
        };
        io::Error::new(kind, err.to_string())
    }
}

pub type Result<T, E = NetError> = std::result::Result<T, E>;
