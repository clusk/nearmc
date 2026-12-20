//! A throwaway OpenSSH server for tests: `sshd` on a free port of
//! 127.0.0.1, with a fresh host key and a fresh home whose client key it
//! lets in. Nothing of the user's own SSH setup is used.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::missing_panics_doc, reason = "test support")]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::known_hosts::KnownHostsFile;
use crate::session::{Prompter, Settings};
use crate::ssh_config;

/// A running server; stopped when dropped.
pub struct Server {
    child: Child,
    pub port: u16,
    /// The client's home: `.ssh/id_ed25519`, `.ssh/known_hosts`.
    pub home: PathBuf,
    /// Files the tests may use on the "server" (the same machine).
    pub data: PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Makes an ed25519 key pair without a passphrase at `path`.
pub fn keygen(path: &Path) {
    let status = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(path)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

/// Starts a server; `None` where there is no `sshd` (the test is skipped).
#[must_use]
pub fn server() -> Option<Server> {
    if !cfg!(unix) {
        return None;
    }
    let sshd = ["/usr/sbin/sshd", "/usr/local/sbin/sshd"].into_iter().find(|p| Path::new(p).exists())?;
    Command::new("ssh-keygen").arg("-?").stderr(Stdio::null()).stdout(Stdio::null()).status().ok()?;
    let dir = tempfile::tempdir().unwrap();
    // The server reports canonical paths: on macOS the temporary directory
    // is under `/var`, a link to `/private/var`.
    let base = dir.path().canonicalize().unwrap();
    let home = base.join("home");
    let data = base.join("data");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    keygen(&dir.path().join("host_key"));
    keygen(&home.join(".ssh/id_ed25519"));
    std::fs::copy(home.join(".ssh/id_ed25519.pub"), dir.path().join("authorized_keys")).unwrap();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let config = dir.path().join("sshd_config");
    std::fs::write(
        &config,
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host_key\nPidFile {d}/sshd.pid\n\
             AuthorizedKeysFile {d}/authorized_keys\nStrictModes no\nUsePAM no\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nSubsystem sftp internal-sftp\n",
            d = dir.path().display()
        ),
    )
    .unwrap();
    let child = Command::new(sshd)
        .args(["-D", "-e", "-f"])
        .arg(&config)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Some(Server { child, port, home, data, _dir: dir })
}

impl Server {
    /// Settings with `config` as `~/.ssh/config` and the test home.
    #[must_use]
    pub fn settings(&self, config: &str) -> Settings {
        Settings {
            config: ssh_config::parse(config, &mut |_| Vec::new()),
            home: self.home.clone(),
            local_user: std::env::var("USER").unwrap_or_else(|_| "root".into()),
            // Never the agent of whoever runs the tests.
            agent: false,
        }
    }

    /// The test home's `known_hosts`.
    #[must_use]
    pub fn known_hosts(&self) -> KnownHostsFile {
        KnownHostsFile::new(self.home.join(".ssh/known_hosts"))
    }

    /// Opens the connection `name` (`127.0.0.1:port`), trusting the key.
    #[must_use]
    pub fn connect(&self) -> String {
        let name = format!("127.0.0.1:{}", self.port);
        crate::remote::connect_with(&name, &self.settings(""), Some(self.known_hosts()), Arc::new(Trusting::default()))
            .unwrap();
        name
    }
}

/// Trusts every host key (counting the questions); knows no password.
#[derive(Default)]
pub struct Trusting(pub AtomicUsize);

impl Prompter for Trusting {
    fn trust_host_key(&self, _: &str, _: &str, fingerprint: &str) -> bool {
        assert!(fingerprint.starts_with("SHA256:"));
        self.0.fetch_add(1, Ordering::SeqCst);
        true
    }
    fn secret(&self, _: &str, _: &str) -> Option<String> {
        None
    }
}
