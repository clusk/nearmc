//! Reader for OpenSSH client configuration (`~/.ssh/config`): hosts for the
//! location menu and how to reach them (user, port, keys, jump hosts).
//!
//! The parser follows `ssh_config(5)`: keywords are case-insensitive, an
//! argument may follow a space or `=`, double quotes group words, and for
//! each keyword the first value obtained wins. `Host` blocks match by
//! glob patterns (`*`, `?`, `!negated`); `Match` blocks are skipped because
//! their conditions need a live connection to evaluate. File access is left
//! to the caller (see [`parse`]) so this module stays pure.

use std::collections::BTreeSet;

/// Nested `Include` deeper than this is ignored (ssh uses the same limit).
const MAX_INCLUDE_DEPTH: usize = 16;

/// Keywords that have no meaning in nearmc and are dropped without a warning.
const QUIET: [&str; 30] = [
    "addkeystoagent",
    "addressfamily",
    "batchmode",
    "canonicalizehostname",
    "checkhostip",
    "ciphers",
    "compression",
    "connectionattempts",
    "connecttimeout",
    "controlmaster",
    "controlpath",
    "controlpersist",
    "forwardx11",
    "forwardx11trusted",
    "gssapiauthentication",
    "hashknownhosts",
    "hostkeyalgorithms",
    "identitiesonly",
    "ignoreunknown",
    "kexalgorithms",
    "loglevel",
    "macs",
    "preferredauthentications",
    "pubkeyacceptedalgorithms",
    "pubkeyacceptedkeytypes",
    "serveraliveinterval",
    "serveralivecountmax",
    "stricthostkeychecking",
    "tcpkeepalive",
    "userknownhostsfile",
];

/// Keywords that matter but nearmc cannot apply; reported to the user.
const UNSUPPORTED: [&str; 8] = [
    "certificatefile",
    "forwardagent",
    "localcommand",
    "permitlocalcommand",
    "remotecommand",
    "requesttty",
    "sendenv",
    "setenv",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Opt {
    key: String,
    args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Scope {
    /// Options before the first `Host`: apply to every host.
    Global,
    Host(Vec<String>),
    /// `Match` blocks are not evaluated.
    Match,
}

#[derive(Clone, Debug)]
struct Block {
    scope: Scope,
    options: Vec<Opt>,
}

/// A parsed configuration with its includes inlined.
#[derive(Clone, Debug, Default)]
pub struct SshConfig {
    blocks: Vec<Block>,
    /// Problems found while reading, for the import preview.
    pub warnings: Vec<String>,
}

/// One concrete host of the configuration with every applicable option
/// resolved and `%`/`~` tokens expanded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigHost {
    /// The name after `Host`, used as the label.
    pub alias: String,
    /// Further names given on the same `Host` line.
    pub other_names: Vec<String>,
    pub hostname: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_files: Vec<String>,
    /// Raw `ProxyJump` value (`none` included).
    pub proxy_jump: Option<String>,
    pub proxy_command: Option<String>,
    pub forwards: Vec<ForwardSpec>,
    /// Options that were set but cannot be imported.
    pub unsupported: Vec<String>,
}

/// Values used to expand `%d`, `%u` and `~`.
#[derive(Clone, Debug)]
pub struct Context {
    /// Home directory as the config sees it (`/home/me`, `C:\Users\me`).
    pub home: String,
    pub local_user: String,
}

/// A tunnel from `LocalForward`, `RemoteForward` or `DynamicForward`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardSpec {
    Local { bind_address: String, bind_port: u16, host: String, port: u16 },
    Remote { bind_address: String, bind_port: u16, host: String, port: u16 },
    Dynamic { bind_address: String, bind_port: u16 },
}

/// One hop of a `ProxyJump` list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpHop {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

/// Parses a configuration. `include` receives each `Include` argument as
/// written (the raw pattern: resolving `~`, relative paths and globs is up to
/// the caller) and returns the matching files as `(name, contents)`, in order.
#[must_use]
pub fn parse(text: &str, include: &mut dyn FnMut(&str) -> Vec<(String, String)>) -> SshConfig {
    let mut config =
        SshConfig { blocks: vec![Block { scope: Scope::Global, options: Vec::new() }], warnings: Vec::new() };
    read_into(&mut config, text, "config", include, 0);
    config
}

fn read_into(
    config: &mut SshConfig,
    text: &str,
    name: &str,
    include: &mut dyn FnMut(&str) -> Vec<(String, String)>,
    depth: usize,
) {
    for (number, raw) in text.lines().enumerate() {
        let Some((key, args)) = split_line(raw) else { continue };
        match key.as_str() {
            "host" => {
                if args.is_empty() {
                    config.warnings.push(format!("{name}:{}: `Host` without a pattern", number + 1));
                }
                config.blocks.push(Block { scope: Scope::Host(args), options: Vec::new() });
            }
            "match" => {
                config.warnings.push(format!(
                    "{name}:{}: `Match {}` is not supported; its options were skipped",
                    number + 1,
                    args.join(" ")
                ));
                config.blocks.push(Block { scope: Scope::Match, options: Vec::new() });
            }
            "include" => {
                if depth >= MAX_INCLUDE_DEPTH {
                    config.warnings.push(format!("{name}:{}: includes nested too deeply", number + 1));
                    continue;
                }
                for pattern in &args {
                    let files = include(pattern);
                    if files.is_empty() && !pattern.contains(['*', '?']) {
                        config.warnings.push(format!("{name}:{}: included file `{pattern}` not found", number + 1));
                    }
                    for (file, contents) in files {
                        read_into(config, &contents, &file, include, depth + 1);
                    }
                }
            }
            _ => {
                if let Some(block) = config.blocks.last_mut() {
                    block.options.push(Opt { key, args });
                }
            }
        }
    }
}

/// `Keyword args…` or `Keyword=args…` → lower-case keyword and arguments.
fn split_line(raw: &str) -> Option<(String, Vec<String>)> {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let key = line[..end].to_ascii_lowercase();
    let mut rest = line[end..].trim_start();
    if let Some(stripped) = rest.strip_prefix('=') {
        rest = stripped.trim_start();
    }
    Some((key, split_args(rest)))
}

fn split_args(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '#' if !quoted && !started => break,
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// Glob match with `*` and `?`, ASCII case-insensitive like ssh.
#[must_use]
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().map(|c| c.to_ascii_lowercase()).collect();
    let n: Vec<char> = name.chars().map(|c| c.to_ascii_lowercase()).collect();
    let (mut pi, mut ni) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            backtrack = Some((pi, ni));
            pi += 1;
        } else if let Some((bp, bn)) = backtrack {
            pi = bp + 1;
            ni = bn + 1;
            backtrack = Some((bp, bn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

fn is_concrete(pattern: &str) -> bool {
    !pattern.starts_with('!') && !pattern.contains(['*', '?'])
}

/// ssh: a `Host` line applies if any pattern matches and no negated one does.
fn host_line_matches(patterns: &[String], name: &str) -> bool {
    let mut matched = false;
    for pattern in patterns {
        if let Some(negated) = pattern.strip_prefix('!') {
            if glob(negated, name) {
                return false;
            }
        } else if glob(pattern, name) {
            matched = true;
        }
    }
    matched
}

impl SshConfig {
    /// Concrete hosts in file order: the first plain name of each `Host`
    /// line, plus the line's other plain names.
    #[must_use]
    pub fn hosts(&self) -> Vec<(String, Vec<String>)> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for block in &self.blocks {
            let Scope::Host(patterns) = &block.scope else { continue };
            let names: Vec<String> = patterns
                .iter()
                .filter(|p| is_concrete(p))
                .filter(|p| seen.insert(p.to_ascii_lowercase()))
                .cloned()
                .collect();
            if let Some((first, rest)) = names.split_first() {
                out.push((first.clone(), rest.to_vec()));
            }
        }
        out
    }

    /// Every option for `alias`, in the order ssh would see them.
    fn options_for<'a>(&'a self, alias: &'a str) -> impl Iterator<Item = &'a Opt> + 'a {
        self.blocks
            .iter()
            .filter(move |b| match &b.scope {
                Scope::Global => true,
                Scope::Host(patterns) => host_line_matches(patterns, alias),
                Scope::Match => false,
            })
            .flat_map(|b| b.options.iter())
    }

    /// Resolves the options of one concrete host.
    #[must_use]
    pub fn resolve(&self, alias: &str, other_names: &[String], context: &Context) -> ConfigHost {
        let mut host =
            ConfigHost { alias: alias.to_owned(), other_names: other_names.to_vec(), ..ConfigHost::default() };
        let mut hostname: Option<String> = None;
        let mut seen = BTreeSet::new();
        let mut raw_identities = Vec::new();
        let mut unsupported = BTreeSet::new();
        for opt in self.options_for(alias) {
            let first = seen.insert(opt.key.clone());
            let value = opt.args.join(" ");
            match opt.key.as_str() {
                "hostname" if first => hostname = Some(value),
                "user" if first => host.user = Some(value),
                "port" if first => host.port = value.parse().ok(),
                "proxyjump" if first => host.proxy_jump = Some(value),
                "proxycommand" if first => host.proxy_command = Some(value),
                "identityfile" => raw_identities.push(value),
                "localforward" | "remoteforward" | "dynamicforward" => match parse_forward(&opt.key, &opt.args) {
                    Some(spec) => host.forwards.push(spec),
                    None => {
                        unsupported.insert(format!("{} {value}", keyword_name(&opt.key)));
                    }
                },
                key if UNSUPPORTED.contains(&key) => {
                    unsupported.insert(keyword_name(key).to_owned());
                }
                _ => {}
            }
        }
        // ProxyJump wins over ProxyCommand when both are set, as in ssh.
        if host.proxy_jump.is_some() {
            host.proxy_command = None;
        }
        host.hostname = expand_tokens(hostname.as_deref().unwrap_or(alias), alias, alias, None, None, context);
        let user = host.user.clone();
        host.identity_files = raw_identities
            .iter()
            .filter(|p| !p.eq_ignore_ascii_case("none"))
            .map(|p| expand_tokens(p, alias, &host.hostname, user.as_deref(), host.port, context))
            .collect();
        host.unsupported = unsupported.into_iter().collect();
        host
    }

    /// Keywords present in the file that nearmc ignores without a warning
    /// and does not know either: reported once for the whole file.
    #[must_use]
    pub fn unknown_keywords(&self) -> Vec<String> {
        const KNOWN: [&str; 9] = [
            "hostname",
            "user",
            "port",
            "proxyjump",
            "proxycommand",
            "identityfile",
            "localforward",
            "remoteforward",
            "dynamicforward",
        ];
        let mut out = BTreeSet::new();
        for opt in self.blocks.iter().flat_map(|b| &b.options) {
            let key = opt.key.as_str();
            if !KNOWN.contains(&key) && !QUIET.contains(&key) && !UNSUPPORTED.contains(&key) {
                out.insert(opt.key.clone());
            }
        }
        out.into_iter().collect()
    }
}

fn keyword_name(key: &str) -> &str {
    match key {
        "certificatefile" => "CertificateFile",
        "forwardagent" => "ForwardAgent",
        "localcommand" => "LocalCommand",
        "permitlocalcommand" => "PermitLocalCommand",
        "remotecommand" => "RemoteCommand",
        "requesttty" => "RequestTTY",
        "sendenv" => "SendEnv",
        "setenv" => "SetEnv",
        "localforward" => "LocalForward",
        "remoteforward" => "RemoteForward",
        "dynamicforward" => "DynamicForward",
        other => other,
    }
}

/// Expands `~`, `%%`, `%d`, `%u`, `%n`, `%h`, `%r` and `%p`.
fn expand_tokens(
    value: &str,
    alias: &str,
    hostname: &str,
    user: Option<&str>,
    port: Option<u16>,
    context: &Context,
) -> String {
    let value = match value.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{}{rest}", context.home),
        _ => value.to_owned(),
    };
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') | None => out.push('%'),
            Some('d') => out.push_str(&context.home),
            Some('u') => out.push_str(&context.local_user),
            Some('n') => out.push_str(alias),
            Some('h') => out.push_str(hostname),
            Some('r') => out.push_str(user.unwrap_or(&context.local_user)),
            Some('p') => out.push_str(&port.unwrap_or(22).to_string()),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
        }
    }
    out
}

/// Splits `host:port`, `[v6]:port` or a bare `port`.
fn split_host_port(text: &str) -> Option<(Option<String>, u16)> {
    if let Some(rest) = text.strip_prefix('[') {
        let (host, port) = rest.split_once("]:")?;
        return Some((Some(host.to_owned()), port.parse().ok()?));
    }
    match text.rsplit_once(':') {
        Some((host, port)) => Some((Some(host.to_owned()), port.parse().ok()?)),
        None => Some((None, text.parse().ok()?)),
    }
}

/// `LocalForward [bind:]port host:hostport`, `DynamicForward [bind:]port`.
/// Unix socket forwards return `None`.
fn parse_forward(key: &str, args: &[String]) -> Option<ForwardSpec> {
    let (bind_host, bind_port) = split_host_port(args.first()?)?;
    let bind_address = match bind_host.as_deref() {
        None | Some("" | "localhost") => "127.0.0.1".to_owned(),
        Some("*") => "0.0.0.0".to_owned(),
        Some(other) => other.to_owned(),
    };
    if key == "dynamicforward" {
        return (args.len() == 1).then_some(ForwardSpec::Dynamic { bind_address, bind_port });
    }
    let (host, port) = split_host_port(args.get(1)?)?;
    let host = host.filter(|h| !h.is_empty())?;
    Some(if key == "localforward" {
        ForwardSpec::Local { bind_address, bind_port, host, port }
    } else {
        ForwardSpec::Remote { bind_address, bind_port, host, port }
    })
}

/// Parses a `ProxyJump` list: `a,user@b:2222,ssh://c`. `none` gives an
/// empty list.
#[must_use]
pub fn parse_proxy_jump(value: &str) -> Vec<JumpHop> {
    if value.trim().eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    value
        .split(',')
        .map(str::trim)
        .filter(|hop| !hop.is_empty())
        .map(|hop| {
            let hop = hop.strip_prefix("ssh://").unwrap_or(hop);
            let (user, rest) = match hop.rsplit_once('@') {
                Some((user, rest)) => (Some(user.to_owned()), rest),
                None => (None, hop),
            };
            match split_host_port(rest) {
                Some((Some(host), port)) if !host.is_empty() => JumpHop { user, host, port: Some(port) },
                _ => JumpHop { user, host: rest.trim_start_matches('[').trim_end_matches(']').to_owned(), port: None },
            }
        })
        .collect()
}

/// Recognises the classic bastion `ProxyCommand ssh [-q] [-W %h:%p] jump`
/// (also with `-W` after the host) and returns the jump host.
#[must_use]
pub fn proxy_command_jump(command: &str) -> Option<JumpHop> {
    let words = split_args(command);
    let (program, rest) = words.split_first()?;
    let program = program.rsplit(['/', '\\']).next()?.trim_end_matches(".exe");
    if program != "ssh" {
        return None;
    }
    let mut target = None;
    let mut port = None;
    let mut user = None;
    let mut forward = false;
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-W" => forward = words.next().is_some_and(|w| w == "%h:%p" || w == "[%h]:%p"),
            "-p" => port = words.next().and_then(|p| p.parse().ok()),
            "-l" => user = words.next().cloned(),
            "-q" | "-A" | "-T" | "-x" | "-4" | "-6" | "-C" => {}
            w if w.starts_with('-') => return None,
            w if target.is_none() => target = Some(w.to_owned()),
            _ => return None,
        }
    }
    if !forward {
        return None;
    }
    let mut hop = parse_proxy_jump(&target?).into_iter().next()?;
    hop.port = hop.port.or(port);
    hop.user = hop.user.or(user);
    Some(hop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context { home: "/home/me".into(), local_user: "me".into() }
    }

    fn no_includes(_: &str) -> Vec<(String, String)> {
        Vec::new()
    }

    fn host(config: &SshConfig, alias: &str) -> ConfigHost {
        config.resolve(alias, &[], &context())
    }

    #[test]
    fn first_value_wins_and_wildcards_apply() {
        let text = "\
# comment
User global

Host web web.alias
    HostName=10.0.0.5
    Port 2222
    IdentityFile ~/.ssh/web_ed25519

Host *.prod !db.prod
    User deploy
    Port 2200

Host *
    User fallback
    IdentityFile %d/.ssh/id_ed25519
";
        let config = parse(text, &mut no_includes);
        assert_eq!(config.hosts(), vec![("web".to_owned(), vec!["web.alias".to_owned()])]);
        let web = host(&config, "web");
        assert_eq!(web.hostname, "10.0.0.5");
        // `User global` comes before every Host block, so it wins.
        assert_eq!(web.user.as_deref(), Some("global"));
        assert_eq!(web.port, Some(2222));
        assert_eq!(web.identity_files, vec!["/home/me/.ssh/web_ed25519", "/home/me/.ssh/id_ed25519"]);

        let config = parse(&text.replace("User global\n", ""), &mut no_includes);
        let api = host(&config, "api.prod");
        assert_eq!((api.user.as_deref(), api.port), (Some("deploy"), Some(2200)));
        assert_eq!(api.hostname, "api.prod");
        let db = host(&config, "db.prod");
        assert_eq!((db.user.as_deref(), db.port), (Some("fallback"), None));
    }

    #[test]
    fn quotes_comments_and_tokens() {
        let text = "Host \"my box\" other\n  HostName %h.example.com\n  IdentityFile \"~/keys/my key\" # trailing\n  User root\n";
        let config = parse(text, &mut no_includes);
        assert_eq!(config.hosts()[0].0, "my box");
        let h = host(&config, "my box");
        assert_eq!(h.hostname, "my box.example.com");
        assert_eq!(h.identity_files, vec!["/home/me/keys/my key"]);
    }

    #[test]
    fn includes_are_inlined_and_match_is_skipped() {
        let text = "Include conf.d/*\nHost a\n  User ua\nMatch host b\n  User ignored\nHost b\n  Port 1\n";
        let mut asked = Vec::new();
        let mut include = |pattern: &str| {
            asked.push(pattern.to_owned());
            vec![("conf.d/x".to_owned(), "Host inc\n  HostName inc.example.com\n".to_owned())]
        };
        let config = parse(text, &mut include);
        assert_eq!(asked, vec!["conf.d/*"]);
        let names: Vec<String> = config.hosts().into_iter().map(|h| h.0).collect();
        assert_eq!(names, vec!["inc", "a", "b"]);
        assert_eq!(host(&config, "inc").hostname, "inc.example.com");
        assert_eq!(host(&config, "a").user.as_deref(), Some("ua"));
        assert_eq!(host(&config, "b").user, None);
        assert!(config.warnings.iter().any(|w| w.contains("Match")));
    }

    #[test]
    fn forwards_jumps_and_unsupported_options() {
        let text = "Host t\n  LocalForward 8080 localhost:80\n  LocalForward *:5432 [fd00::1]:5432\n  RemoteForward 9000 127.0.0.1:3000\n  DynamicForward 1080\n  LocalForward /tmp/a.sock /tmp/b.sock\n  ForwardAgent yes\n  ProxyJump admin@bastion:2222,inner\n  ProxyCommand ssh -W %h:%p other\n  FooBar 1\n";
        let config = parse(text, &mut no_includes);
        let t = host(&config, "t");
        assert_eq!(
            t.forwards,
            vec![
                ForwardSpec::Local {
                    bind_address: "127.0.0.1".into(),
                    bind_port: 8080,
                    host: "localhost".into(),
                    port: 80
                },
                ForwardSpec::Local {
                    bind_address: "0.0.0.0".into(),
                    bind_port: 5432,
                    host: "fd00::1".into(),
                    port: 5432
                },
                ForwardSpec::Remote {
                    bind_address: "127.0.0.1".into(),
                    bind_port: 9000,
                    host: "127.0.0.1".into(),
                    port: 3000
                },
                ForwardSpec::Dynamic { bind_address: "127.0.0.1".into(), bind_port: 1080 },
            ]
        );
        assert_eq!(t.unsupported, vec!["ForwardAgent", "LocalForward /tmp/a.sock /tmp/b.sock"]);
        assert_eq!(t.proxy_command, None, "ProxyJump wins");
        assert_eq!(
            parse_proxy_jump(t.proxy_jump.as_deref().unwrap_or_default()),
            vec![
                JumpHop { user: Some("admin".into()), host: "bastion".into(), port: Some(2222) },
                JumpHop { user: None, host: "inner".into(), port: None },
            ]
        );
        assert_eq!(config.unknown_keywords(), vec!["foobar"]);
        assert_eq!(parse_proxy_jump("none"), Vec::new());
    }

    #[test]
    fn proxy_command_bastions() {
        let hop =
            |user: Option<&str>, host: &str, port| JumpHop { user: user.map(str::to_owned), host: host.into(), port };
        assert_eq!(proxy_command_jump("ssh -W %h:%p bastion"), Some(hop(None, "bastion", None)));
        assert_eq!(
            proxy_command_jump("/usr/bin/ssh -q jump@gw -W %h:%p -p 2200"),
            Some(hop(Some("jump"), "gw", Some(2200)))
        );
        assert_eq!(proxy_command_jump("ssh.exe -l me gw -W [%h]:%p"), Some(hop(Some("me"), "gw", None)));
        assert_eq!(proxy_command_jump("ssh gw nc %h %p"), None);
        assert_eq!(proxy_command_jump("cloudflared access ssh --hostname %h"), None);
    }

    #[test]
    fn glob_patterns() {
        assert!(glob("*", "anything"));
        assert!(glob("web-?.prod", "WEB-1.prod"));
        assert!(glob("*.example.*", "a.example.com"));
        assert!(!glob("*.example.com", "example.com"));
        assert!(host_line_matches(&["*".into(), "!secret".into()], "open"));
        assert!(!host_line_matches(&["*".into(), "!secret".into()], "secret"));
    }
}
