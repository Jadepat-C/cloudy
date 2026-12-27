//! Encryption at rest for secrets kept in the database (authenticator secrets). AES-256-GCM with a key from
//! SECRET_KEY (64 hex characters; `cloudy gen-key`). Stored as "enc:v1:<hex nonce+ciphertext>".

use std::sync::OnceLock;

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit},
};

const PREFIX: &str = "enc:v1:";
static KEY: OnceLock<Option<Aes256Gcm>> = OnceLock::new();

/// A cipher from a 64-hex-character key (as made by `cloudy gen-key`).
pub fn cipher(hex_key: &str) -> anyhow::Result<Aes256Gcm> {
    let bytes = hex::decode(hex_key.trim()).map_err(|_| anyhow::anyhow!("SECRET_KEY must be 64 hex characters (run `cloudy gen-key`)"))?;
    anyhow::ensure!(bytes.len() == 32, "SECRET_KEY must be 64 hex characters (run `cloudy gen-key`)");
    Aes256Gcm::new_from_slice(&bytes).map_err(|_| anyhow::anyhow!("bad SECRET_KEY"))
}

pub fn init(hex_key: Option<&str>) -> anyhow::Result<()> {
    let cipher = match hex_key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => Some(cipher(k)?),
        None => {
            tracing::warn!("SECRET_KEY is not set: 2FA secrets are stored unencrypted");
            None
        }
    };
    let _ = KEY.set(cipher);
    Ok(())
}

pub fn enabled() -> bool {
    KEY.get().is_some_and(|k| k.is_some())
}

pub fn new_key() -> String {
    let mut k = [0u8; 32];
    getrandom::fill(&mut k).expect("os rng");
    hex::encode(k)
}

pub fn is_sealed(v: &str) -> bool {
    v.starts_with(PREFIX)
}

/// Encrypts (no-op without a key, for empty values, or if already encrypted).
pub fn seal(plain: &str) -> String {
    let Some(Some(c)) = KEY.get() else { return plain.to_string() };
    seal_with(c, plain)
}

/// `seal` with an explicit key.
pub fn seal_with(c: &Aes256Gcm, plain: &str) -> String {
    if plain.is_empty() || is_sealed(plain) {
        return plain.to_string();
    }
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).expect("os rng");
    let ct = c.encrypt(&Nonce::from(nonce), plain.as_bytes()).expect("aes-gcm encrypt");
    format!("{PREFIX}{}{}", hex::encode(nonce), hex::encode(ct))
}

/// Decrypts a stored value; plain (old) values come back unchanged.
pub fn open(stored: &str) -> anyhow::Result<String> {
    if !is_sealed(stored) {
        return Ok(stored.to_string());
    }
    let Some(Some(c)) = KEY.get() else { anyhow::bail!("an encrypted secret needs SECRET_KEY") };
    open_with(c, stored)
}

/// `open` with an explicit key.
pub fn open_with(c: &Aes256Gcm, stored: &str) -> anyhow::Result<String> {
    let Some(hexed) = stored.strip_prefix(PREFIX) else { return Ok(stored.to_string()) };
    let raw = hex::decode(hexed)?;
    anyhow::ensure!(raw.len() > 12, "bad encrypted value");
    let nonce: [u8; 12] = raw[..12].try_into()?;
    let pt = c.decrypt(&Nonce::from(nonce), &raw[12..]).map_err(|_| anyhow::anyhow!("can't decrypt a secret: wrong SECRET_KEY?"))?;
    Ok(String::from_utf8(pt)?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip() {
        super::init(Some(&super::new_key())).unwrap();
        let s = super::seal("https://discord.com/api/webhooks/1/abc");
        assert!(s.starts_with("enc:v1:") && !s.contains("discord"));
        assert_eq!(super::open(&s).unwrap(), "https://discord.com/api/webhooks/1/abc");
        assert_ne!(super::seal("x"), super::seal("x")); // fresh nonce each time
        assert_eq!(super::open("plain old value").unwrap(), "plain old value");
        assert_eq!(super::seal(&s), s); // never double-encrypted
    }
}
