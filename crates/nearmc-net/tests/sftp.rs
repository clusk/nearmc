//! Against a real OpenSSH server started for the test (skipped where there
//! is no `sshd`): logging in with a key, the host key question, SFTP calls.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use nearmc_net::known_hosts::KnownHostsFile;
use nearmc_net::testing::{Trusting, keygen, server};
use nearmc_net::{Kind, remote};

#[test]
fn key_login_host_key_and_files() {
    let Some(server) = server() else {
        eprintln!("sshd není k dispozici, test přeskočen");
        return;
    };
    let config = format!("Host testovaci\n  HostName 127.0.0.1\n  Port {}\n", server.port);
    let settings = server.settings(&config);
    let known = KnownHostsFile::new(server.home.join(".ssh/known_hosts"));
    let yes = Arc::new(Trusting::default());
    let remote = remote::connect_with("testovaci", &settings, Some(known.clone()), yes.clone()).unwrap();
    assert_eq!(yes.0.load(Ordering::SeqCst), 1);
    assert!(std::fs::read_to_string(known.path()).unwrap().contains(&format!("[127.0.0.1]:{}", server.port)));
    // The same name gives the same connection.
    assert!(Arc::ptr_eq(&remote, &remote::get("testovaci").unwrap()));

    let dir = server.home.join("vzdálený");
    let dir = dir.to_string_lossy();
    remote.mkdir(&dir).unwrap();
    let file = format!("{dir}/pozdrav.txt");
    let mut out = remote.create(&file, true).unwrap();
    out.write_all("Ahoj ze serveru\n".repeat(20_000).as_bytes()).unwrap();
    drop(out);
    assert!(remote.create(&file, true).is_err(), "a new file must not replace one");
    let mut text = String::new();
    remote.open(&file).unwrap().read_to_string(&mut text).unwrap();
    assert_eq!(text, "Ahoj ze serveru\n".repeat(20_000));
    remote.symlink(&format!("{dir}/odkaz"), "pozdrav.txt").unwrap();
    let mut names: Vec<(String, Kind, u64)> =
        remote.list(&dir).unwrap().into_iter().map(|e| (e.name, e.kind, e.size)).collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(names[1], ("pozdrav.txt".into(), Kind::File, 320_000));
    assert_eq!(names[0].1, Kind::Symlink);
    assert_eq!(remote.read_link(&format!("{dir}/odkaz")).unwrap(), "pozdrav.txt");
    remote.rename(&file, &format!("{dir}/nový.txt")).unwrap();
    let missing = remote.stat(&file).unwrap_err();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(missing.to_string(), "neexistuje");
    remote.remove_file(&format!("{dir}/nový.txt")).unwrap();
    remote.remove_file(&format!("{dir}/odkaz")).unwrap();
    remote.remove_dir(&dir).unwrap();
    remote::disconnect("testovaci");
    assert!(remote::get("testovaci").is_none());

    // The key is known now: no question the second time.
    let remote = remote::connect_with("testovaci", &settings, Some(known), yes.clone()).unwrap();
    assert_eq!(yes.0.load(Ordering::SeqCst), 1);
    assert!(remote.home().starts_with('/'));
    remote::disconnect("testovaci");
}

#[test]
fn a_changed_host_key_is_refused() {
    let Some(server) = server() else { return };
    let settings = server.settings("");
    let known = server.home.join(".ssh/known_hosts");
    // Some other key recorded for this server.
    keygen(&server.home.join("jiny"));
    let other = std::fs::read_to_string(server.home.join("jiny.pub")).unwrap();
    std::fs::write(&known, format!("[127.0.0.1]:{} {other}", server.port)).unwrap();
    let name = format!("127.0.0.1:{}", server.port);
    let err = remote::connect_with(&name, &settings, Some(KnownHostsFile::new(&known)), Arc::new(Trusting::default()))
        .unwrap_err();
    assert!(err.to_string().contains("se změnil"), "{err}");
}

/// `ProxyJump` from `~/.ssh/config`: the target is reached through a
/// channel of the jump host (here the same server twice).
#[test]
fn through_a_jump_host() {
    let Some(server) = server() else { return };
    let config = format!(
        "Host cil\n  HostName 127.0.0.1\n  Port {p}\n  ProxyJump skok\n\nHost skok\n  HostName 127.0.0.1\n  Port {p}\n",
        p = server.port
    );
    let settings = server.settings(&config);
    let plan = settings.plan("cil").unwrap();
    assert_eq!(plan.jumps.iter().map(|j| j.alias.as_str()).collect::<Vec<_>>(), ["skok"]);
    let asked = Arc::new(Trusting::default());
    let remote = remote::connect_with("cil", &settings, Some(server.known_hosts()), asked.clone()).unwrap();
    // One question: the second hop is the same key, recorded meanwhile.
    assert_eq!(asked.0.load(Ordering::SeqCst), 1);
    std::fs::write(server.data.join("přes skok.txt"), "ahoj").unwrap();
    let names: Vec<String> = remote.list(&server.data.to_string_lossy()).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["přes skok.txt"]);
    remote::disconnect("cil");
}

/// An encrypted key: the passphrase is asked for while logging in.
#[test]
fn asks_for_the_key_passphrase() {
    struct Passphrase(std::sync::Mutex<Vec<String>>);
    impl nearmc_net::Prompter for Passphrase {
        fn trust_host_key(&self, _: &str, _: &str, _: &str) -> bool {
            true
        }
        fn secret(&self, _: &str, prompt: &str) -> Option<String> {
            self.0.lock().unwrap().push(prompt.to_string());
            Some("tajné heslo".to_string())
        }
    }
    let Some(server) = server() else { return };
    let key = server.home.join(".ssh/id_ed25519");
    let status = std::process::Command::new("ssh-keygen")
        .args(["-q", "-p", "-N", "tajné heslo", "-f"])
        .arg(&key)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let asker = Arc::new(Passphrase(std::sync::Mutex::new(Vec::new())));
    let name = format!("127.0.0.1:{}", server.port);
    let remote = remote::connect_with(&name, &server.settings(""), Some(server.known_hosts()), asker.clone()).unwrap();
    assert_eq!(*asker.0.lock().unwrap(), ["Heslo ke klíči id_ed25519:"]);
    assert!(remote.home().starts_with('/'));
    remote::disconnect(&name);
}
