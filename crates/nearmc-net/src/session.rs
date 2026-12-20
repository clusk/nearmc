//! Connecting: where to (from `~/.ssh/config`), the host key check against
//! `known_hosts`, logging in and `ProxyJump` chains.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use nearmc_core::{t, tf};
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::AgentClient;
use russh::keys::{PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect, MethodKind};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use crate::error::{NetError, Result};
use crate::keys::{decode_private_key, fingerprint};
use crate::known_hosts::{HostKeyStatus, KnownHostsFile, fingerprints};
use crate::ssh_config::{self, Context, SshConfig};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Logging in includes the user typing a password.
const AUTH_TIMEOUT: Duration = Duration::from_mins(5);

/// What the connection needs to ask the user. Called from network threads;
/// the calls block until the user answers.
pub trait Prompter: Send + Sync {
    /// A server whose key is not in `known_hosts`: trust it (and record it)?
    /// `server` names it for the user: `alias (host:port)` or `host:port`.
    fn trust_host_key(&self, server: &str, algorithm: &str, fingerprint: &str) -> bool;
    /// A password or key passphrase; `None` when the user cancels.
    fn secret(&self, title: &str, prompt: &str) -> Option<String>;
}

/// One server to log into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The name as written (an alias from `~/.ssh/config` or an address).
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Key files to try after the agent.
    pub identity_files: Vec<PathBuf>,
    /// Offer the keys of the running ssh-agent.
    pub agent: bool,
}

/// The hops to a server: jump hosts (outermost first), then the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub jumps: Vec<Target>,
    pub target: Target,
}

/// The user's SSH settings: config, home and local user name.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub config: SshConfig,
    pub home: PathBuf,
    pub local_user: String,
    /// Use the running ssh-agent (`SSH_AUTH_SOCK`, the Windows agent pipe).
    pub agent: bool,
}

impl Settings {
    /// Reads `~/.ssh/config` (with its `Include`s) of the current user.
    #[must_use]
    pub fn load() -> Self {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or_default(PathBuf::from);
        let local_user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        let ssh = home.join(".ssh");
        let text = std::fs::read_to_string(ssh.join("config")).unwrap_or_default();
        let mut include = |pattern: &str| -> Vec<(String, String)> {
            let path = match pattern.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None if PathBuf::from(pattern).is_absolute() => PathBuf::from(pattern),
                None => ssh.join(pattern),
            };
            // A plain file; globs in `Include` are not expanded yet.
            std::fs::read_to_string(&path).map_or_default(|text| vec![(path.to_string_lossy().into_owned(), text)])
        };
        let config = ssh_config::parse(&text, &mut include);
        Self { config, home, local_user, agent: true }
    }

    /// Hosts named in the config (no wildcards), for the location menu.
    #[must_use]
    pub fn hosts(&self) -> Vec<String> {
        self.config.hosts().into_iter().map(|(name, _)| name).collect()
    }

    /// How to reach `destination`: `alias`, `host`, `user@host`, `host:port`
    /// or `user@host:port`, with what the config says about it.
    ///
    /// # Errors
    /// [`NetError::BadDestination`] for an empty name or a bad port.
    pub fn plan(&self, destination: &str) -> Result<Plan> {
        let target = self.target(destination)?;
        let mut jumps = Vec::new();
        let mut next = self.jump_of(&target.alias);
        // Jump hosts may have jump hosts of their own; ssh limits that too.
        while let Some(hops) = next.take() {
            if jumps.len() > 8 {
                return Err(NetError::BadDestination(tf!(
                    "{destination}: příliš mnoho ProxyJump",
                    "{destination}: too many ProxyJump hops"
                )));
            }
            let mut first = None;
            let mut chain = Vec::new();
            for hop in hops {
                let text = match (&hop.user, hop.port) {
                    (Some(user), Some(port)) => format!("{user}@{}:{port}", hop.host),
                    (Some(user), None) => format!("{user}@{}", hop.host),
                    (None, Some(port)) => format!("{}:{port}", hop.host),
                    (None, None) => hop.host.clone(),
                };
                let target = self.target(&text)?;
                first.get_or_insert_with(|| target.alias.clone());
                chain.push(target);
            }
            next = first.and_then(|alias| self.jump_of(&alias));
            chain.extend(jumps);
            jumps = chain;
        }
        Ok(Plan { jumps, target })
    }

    fn jump_of(&self, alias: &str) -> Option<Vec<ssh_config::JumpHop>> {
        let host = self.config.resolve(alias, &[], &self.context());
        host.proxy_jump.filter(|j| !j.eq_ignore_ascii_case("none")).map(|j| ssh_config::parse_proxy_jump(&j))
    }

    fn context(&self) -> Context {
        Context { home: self.home.to_string_lossy().into_owned(), local_user: self.local_user.clone() }
    }

    fn target(&self, destination: &str) -> Result<Target> {
        let bad = || NetError::BadDestination(destination.to_string());
        let (user, rest) = match destination.rsplit_once('@') {
            Some((user, rest)) => (Some(user.to_string()), rest),
            None => (None, destination),
        };
        let (name, port) = match rest.rsplit_once(':') {
            Some((name, port)) if !name.contains(':') => (name, Some(port.parse::<u16>().map_err(|_| bad())?)),
            _ => (rest, None),
        };
        let name = name.trim_start_matches('[').trim_end_matches(']');
        if name.is_empty() {
            return Err(bad());
        }
        let config = self.config.resolve(name, &[], &self.context());
        let mut identity_files: Vec<PathBuf> = config.identity_files.iter().map(|f| self.expand(f)).collect();
        if identity_files.is_empty() {
            let ssh = self.home.join(".ssh");
            identity_files = ["id_ed25519", "id_ecdsa", "id_rsa"].iter().map(|n| ssh.join(n)).collect();
        }
        Ok(Target {
            alias: name.to_string(),
            host: config.hostname,
            port: port.or(config.port).unwrap_or(22),
            user: user.or(config.user).unwrap_or_else(|| self.local_user.clone()),
            identity_files,
            agent: self.agent,
        })
    }

    fn expand(&self, path: &str) -> PathBuf {
        match path.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => PathBuf::from(path),
        }
    }
}

/// An authenticated connection. Jump host sessions stay alive inside it.
pub struct Session {
    handle: client::Handle<Handler>,
    _via: Option<Box<Session>>,
}

impl Session {
    /// Opens the SFTP subsystem.
    ///
    /// # Errors
    /// The server has no SFTP or the connection is gone.
    pub async fn sftp(&self) -> Result<russh_sftp::client::SftpSession> {
        let mut channel = self.handle.channel_open_session().await?;
        channel.request_subsystem(true, "sftp").await?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => break,
                Some(ChannelMsg::Failure) | None => return Err(NetError::NoSftp),
                Some(_) => {}
            }
        }
        Ok(russh_sftp::client::SftpSession::new(channel.into_stream()).await?)
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub async fn disconnect(&self) {
        let _ = self.handle.disconnect(Disconnect::ByApplication, "", "en").await;
    }
}

/// russh events of one hop: the host key check.
struct Handler {
    /// How the user named this hop (an alias from `~/.ssh/config`).
    alias: String,
    host: String,
    port: u16,
    known_hosts: Option<KnownHostsFile>,
    prompter: Arc<dyn Prompter>,
    /// Why the key was refused (russh itself only says it was).
    rejection: Arc<Mutex<Option<NetError>>>,
}

impl Handler {
    fn verify(&self, key: &PublicKey) -> Result<()> {
        let (host, port) = (self.host.clone(), self.port);
        let fp = fingerprint(key);
        let status = match &self.known_hosts {
            Some(file) => file.check(&self.host, self.port, key)?,
            None => HostKeyStatus::Unknown,
        };
        match status {
            HostKeyStatus::Trusted => Ok(()),
            HostKeyStatus::Revoked => Err(NetError::HostKeyRevoked { host, port, fingerprint: fp }),
            HostKeyStatus::Mismatch { known } => Err(NetError::HostKeyChanged {
                host,
                port,
                presented: fp,
                known: fingerprints(&known),
                lines: known.iter().map(|(line, _)| *line).collect(),
            }),
            HostKeyStatus::Unknown => {
                let algorithm = key.algorithm().as_str().to_owned();
                let prompter = Arc::clone(&self.prompter);
                let place = if self.port == 22 { self.host.clone() } else { format!("{}:{}", self.host, self.port) };
                let server = if self.alias == self.host { place } else { format!("{} ({place})", self.alias) };
                let trusted = tokio::task::block_in_place(|| prompter.trust_host_key(&server, &algorithm, &fp));
                if !trusted {
                    return Err(NetError::HostKeyRejected { host, port });
                }
                match &self.known_hosts {
                    Some(file) => file.add(&self.host, self.port, key),
                    None => Ok(()),
                }
            }
        }
    }
}

impl client::Handler for Handler {
    type Error = russh::Error;

    #[allow(clippy::unused_async_trait_impl, reason = "the host key question blocks in place")]
    async fn check_server_key(&mut self, server_key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(cert) => PublicKey::new(cert.public_key().clone(), ""),
        };
        match self.verify(&key) {
            Ok(()) => Ok(true),
            Err(err) => {
                *self.rejection.lock().unwrap_or_else(PoisonError::into_inner) = Some(err);
                Ok(false)
            }
        }
    }
}

/// Connects along `plan`, each hop inside a channel of the one before
/// (like `ssh -J`). `known_hosts` is `~/.ssh/known_hosts` unless given.
///
/// # Errors
/// The first hop that fails, and why.
pub async fn connect(plan: &Plan, known_hosts: Option<KnownHostsFile>, prompter: Arc<dyn Prompter>) -> Result<Session> {
    let known_hosts = known_hosts.or_else(KnownHostsFile::user_default);
    let mut previous: Option<Session> = None;
    for hop in plan.jumps.iter().chain(std::iter::once(&plan.target)) {
        let session = match previous.take() {
            None => {
                let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((hop.host.as_str(), hop.port)))
                    .await
                    .map_err(|_| NetError::Timeout(t!("připojení", "connection")))??;
                tcp.set_nodelay(true)?;
                establish(hop, tcp, None, known_hosts.clone(), Arc::clone(&prompter)).await?
            }
            Some(via) => {
                let channel = tokio::time::timeout(
                    CONNECT_TIMEOUT,
                    via.handle.channel_open_direct_tcpip(hop.host.clone(), u32::from(hop.port), "127.0.0.1", 0),
                )
                .await
                .map_err(|_| NetError::Timeout(t!("připojení přes ProxyJump", "connection via ProxyJump")))??;
                let stream = channel.into_stream();
                establish(hop, stream, Some(Box::new(via)), known_hosts.clone(), Arc::clone(&prompter)).await?
            }
        };
        previous = Some(session);
    }
    previous.ok_or(NetError::SessionClosed)
}

async fn establish<S>(
    target: &Target,
    stream: S,
    via: Option<Box<Session>>,
    known_hosts: Option<KnownHostsFile>,
    prompter: Arc<dyn Prompter>,
) -> Result<Session>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let rejection = Arc::new(Mutex::new(None));
    let handler = Handler {
        alias: target.alias.clone(),
        host: target.host.clone(),
        port: target.port,
        known_hosts,
        prompter: Arc::clone(&prompter),
        rejection: Arc::clone(&rejection),
    };
    let config = Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        nodelay: true,
        ..client::Config::default()
    });
    // No timeout around the handshake: the user may be reading the host key
    // question. The TCP connect above has one.
    let mut handle = match client::connect_stream(config, stream, handler).await {
        Ok(handle) => handle,
        Err(err) => {
            let reason = rejection.lock().unwrap_or_else(PoisonError::into_inner).take();
            return Err(reason.unwrap_or(NetError::Ssh(err)));
        }
    };
    tokio::time::timeout(AUTH_TIMEOUT, authenticate(&mut handle, target, prompter.as_ref()))
        .await
        .map_err(|_| NetError::Timeout(t!("přihlášení", "login")))??;
    Ok(Session { handle, _via: via })
}

/// Agent keys, then key files, then a password (also as
/// keyboard-interactive), as ssh does.
async fn authenticate(handle: &mut client::Handle<Handler>, target: &Target, prompter: &dyn Prompter) -> Result<()> {
    let user = target.user.as_str();
    let mut tried = Vec::new();
    let mut remaining: Option<Vec<MethodKind>> = None;
    let allowed = |remaining: &Option<Vec<MethodKind>>, method| remaining.as_ref().is_none_or(|r| r.contains(&method));

    if target.agent && try_agent(handle, user, &mut remaining).await? {
        return Ok(());
    }
    if remaining.is_some() {
        tried.push("agent");
    }
    for path in &target.identity_files {
        if !allowed(&remaining, MethodKind::PublicKey) {
            break;
        }
        let Ok(pem) = std::fs::read_to_string(path) else { continue };
        let key = match decode_private_key(&pem, None) {
            Ok(key) => key,
            Err(NetError::PassphraseRequired) => {
                let name = path.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
                let asked = tokio::task::block_in_place(|| {
                    prompter.secret(
                        t!("Heslo ke klíči", "Key passphrase"),
                        &tf!("Heslo ke klíči {name}:", "Passphrase for key {name}:"),
                    )
                });
                let Some(passphrase) = asked else { continue };
                match decode_private_key(&pem, Some(&passphrase)) {
                    Ok(key) => key,
                    Err(_) => continue,
                }
            }
            Err(_) => continue,
        };
        let hash = if key.algorithm().is_rsa() { handle.best_supported_rsa_hash().await?.flatten() } else { None };
        if !tried.contains(&t!("klíč", "key")) {
            tried.push(t!("klíč", "key"));
        }
        let result = handle.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await?;
        if result.success() {
            return Ok(());
        }
        remaining = remaining_methods(&result);
    }
    for attempt in 0..3 {
        let password_ok = allowed(&remaining, MethodKind::Password);
        let keyboard_ok = remaining.as_ref().is_some_and(|r| r.contains(&MethodKind::KeyboardInteractive));
        if !password_ok && !keyboard_ok {
            break;
        }
        let prompt = if attempt == 0 {
            tf!("Heslo pro {user}@{}:", "Password for {user}@{}:", target.host)
        } else {
            tf!("Špatné heslo. Heslo pro {user}@{}:", "Wrong password. Password for {user}@{}:", target.host)
        };
        let Some(password) = tokio::task::block_in_place(|| prompter.secret(t!("Přihlášení", "Login"), &prompt))
        else {
            return Err(NetError::Cancelled);
        };
        if password_ok {
            if !tried.contains(&t!("heslo", "password")) {
                tried.push(t!("heslo", "password"));
            }
            let result = handle.authenticate_password(user, password.as_str()).await?;
            if result.success() {
                return Ok(());
            }
            remaining = remaining_methods(&result);
        }
        if remaining.as_ref().is_some_and(|r| r.contains(&MethodKind::KeyboardInteractive))
            && keyboard_interactive(handle, user, &password).await?
        {
            return Ok(());
        }
    }
    if remaining.is_none() && handle.authenticate_none(user).await?.success() {
        return Ok(());
    }
    Err(NetError::AuthenticationFailed { user: user.to_owned(), host: target.host.clone(), tried })
}

/// The keys in the running SSH agent, if there is one.
async fn try_agent(
    handle: &mut client::Handle<Handler>,
    user: &str,
    remaining: &mut Option<Vec<MethodKind>>,
) -> Result<bool> {
    #[cfg(unix)]
    let agent = AgentClient::connect_env().await;
    #[cfg(windows)]
    let agent = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await;
    let Ok(mut agent) = agent else { return Ok(false) };
    let Ok(identities) = agent.request_identities().await else { return Ok(false) };
    for identity in identities {
        let AgentIdentity::PublicKey { key, .. } = identity else { continue };
        let hash = if key.algorithm().is_rsa() { handle.best_supported_rsa_hash().await?.flatten() } else { None };
        match handle.authenticate_publickey_with(user, key, hash, &mut agent).await {
            Ok(result) if result.success() => return Ok(true),
            Ok(result) => *remaining = remaining_methods(&result),
            // The agent would not sign with this one: try the next.
            Err(_) => {}
        }
    }
    Ok(false)
}

fn remaining_methods(result: &AuthResult) -> Option<Vec<MethodKind>> {
    match result {
        AuthResult::Success => None,
        AuthResult::Failure { remaining_methods, .. } => Some(remaining_methods.to_vec()),
    }
}

/// Answers every hidden prompt with the password (a few rounds at most).
async fn keyboard_interactive(handle: &mut client::Handle<Handler>, user: &str, password: &str) -> Result<bool> {
    let mut response = handle.authenticate_keyboard_interactive_start(user, None).await?;
    for _ in 0..4 {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                let answers =
                    prompts.iter().map(|p| if p.echo { String::new() } else { password.to_owned() }).collect();
                response = handle.authenticate_keyboard_interactive_respond(answers).await?;
            }
        }
    }
    Ok(false)
}
