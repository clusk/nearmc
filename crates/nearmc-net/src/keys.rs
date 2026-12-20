//! Private keys from files and fingerprints.

use russh::keys::ssh_key::HashAlg;
use russh::keys::{PrivateKey, PublicKey};

use crate::error::{NetError, Result};

/// Decodes (and if needed decrypts) a private key in OpenSSH or PEM form.
///
/// # Errors
/// [`NetError::PassphraseRequired`] for an encrypted key without a
/// passphrase, [`NetError::WrongPassphrase`], or a parse error.
pub fn decode_private_key(pem: &str, passphrase: Option<&str>) -> Result<PrivateKey> {
    let passphrase = passphrase.filter(|p| !p.is_empty());
    if let Ok(key) = PrivateKey::from_openssh(pem) {
        if !key.is_encrypted() {
            return Ok(key);
        }
        let pass = passphrase.ok_or(NetError::PassphraseRequired)?;
        return key.decrypt(pass).map_err(|_| NetError::WrongPassphrase);
    }
    match russh::keys::decode_secret_key(pem, passphrase) {
        Ok(key) => Ok(key),
        Err(russh::keys::Error::KeyIsEncrypted) => Err(NetError::PassphraseRequired),
        Err(_) if looks_encrypted(pem) => {
            Err(if passphrase.is_some() { NetError::WrongPassphrase } else { NetError::PassphraseRequired })
        }
        Err(e) => Err(e.into()),
    }
}

/// Parses an OpenSSH public key line (`type base64 [comment]`), skipping
/// a leading options field as in `authorized_keys`.
///
/// # Errors
/// [`NetError::InvalidPublicKey`] if there is no key in the line.
pub fn parse_public_key_line(line: &str) -> Result<PublicKey> {
    let line = line.trim();
    if let Ok(key) = PublicKey::from_openssh(line) {
        return Ok(key);
    }
    line.char_indices()
        .filter(|&(_, c)| c == ' ' || c == '\t')
        .find_map(|(i, _)| PublicKey::from_openssh(line[i..].trim_start()).ok())
        .ok_or_else(|| NetError::InvalidPublicKey(line.chars().take(48).collect()))
}

/// `SHA256:<base64>`, as `ssh-keygen -l` prints it.
#[must_use]
pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

fn looks_encrypted(pem: &str) -> bool {
    pem.contains("ENCRYPTED") || pem.contains("Encryption: aes") || pem.contains("Proc-Type: 4,")
}
