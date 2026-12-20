//! The one error type of the crate, with Czech messages for the UI.

use std::fmt;
use std::io;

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
            Self::Ssh(err) => write!(f, "chyba SSH: {err}"),
            Self::Key(err) => write!(f, "chyba klíče: {err}"),
            Self::Sftp(err) => write!(f, "{}", sftp_message(err)),
            Self::Timeout(what) => write!(f, "{what} trvá příliš dlouho"),
            Self::HostKeyChanged { host, port, presented, known, lines } => write!(
                f,
                "klíč serveru {host}:{port} se změnil ({presented}, v known_hosts na řádku {} je {}); \
                 může jít o útok, připojení odmítnuto",
                lines.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "),
                known.join(", ")
            ),
            Self::HostKeyRevoked { host, port, fingerprint } => {
                write!(f, "klíč serveru {host}:{port} ({fingerprint}) je v known_hosts označen jako zneplatněný")
            }
            Self::HostKeyRejected { host, port } => write!(f, "klíči serveru {host}:{port} jste nedůvěřovali"),
            Self::KnownHostsParse { line, reason } => write!(f, "known_hosts, řádek {line}: {reason}"),
            Self::InvalidPublicKey(line) => write!(f, "neplatný veřejný klíč: {line}"),
            Self::PassphraseRequired => f.write_str("klíč je zašifrovaný a chybí heslo"),
            Self::WrongPassphrase => f.write_str("špatné heslo ke klíči"),
            Self::AuthenticationFailed { user, host, tried } => {
                let tried = if tried.is_empty() { "nic".to_string() } else { tried.join(", ") };
                write!(f, "přihlášení {user}@{host} se nepovedlo (zkoušeno: {tried})")
            }
            Self::Cancelled => f.write_str("zrušeno"),
            Self::NoSftp => f.write_str("server nenabízí SFTP"),
            Self::SessionClosed => f.write_str("spojení se serverem skončilo"),
            Self::BadDestination(text) => write!(f, "nerozumím adrese „{text}“"),
        }
    }
}

/// SFTP status codes in words.
fn sftp_message(err: &russh_sftp::client::error::Error) -> String {
    use russh_sftp::client::error::Error as E;
    use russh_sftp::protocol::StatusCode as C;
    match err {
        E::Status(status) => match status.status_code {
            C::NoSuchFile => "neexistuje".into(),
            C::PermissionDenied => "přístup odepřen".into(),
            C::Failure if !status.error_message.is_empty() => format!("server: {}", status.error_message),
            C::Failure => "server operaci odmítl".into(),
            C::OpUnsupported => "server to neumí".into(),
            C::ConnectionLost | C::NoConnection => "spojení se serverem skončilo".into(),
            _ => format!("server: {}", status.error_message),
        },
        E::Timeout => "server neodpovídá".into(),
        other => format!("chyba SFTP: {other}"),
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
