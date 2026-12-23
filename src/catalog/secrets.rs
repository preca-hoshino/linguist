//! Encryption and authentication for credentials stored in the catalog.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{Context, Result, anyhow, ensure};
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};

/// Context-separated keys derived from the instance's catalog master key.
#[derive(Clone)]
pub struct CatalogSecrets {
    /// Authentication key for configuration fingerprints and master key checks.
    fingerprints: hmac::Key,
    /// Key material for authenticated encryption of upstream credentials.
    upstream: [u8; 32],
    /// Key material for authenticated encryption of the temporary MCP access token.
    mcp_token: [u8; 32],
    /// Key material for authenticated encryption of script-scoped Inspector secrets.
    script_secrets: [u8; 32],
}

impl fmt::Debug for CatalogSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CatalogSecrets").finish_non_exhaustive()
    }
}

impl CatalogSecrets {
    /// Reads the shared 32-byte hex master key from `LINGUIST_CATALOG_KEY`.
    ///
    /// # Errors
    /// Returns an error if the key is missing or malformed.
    pub fn from_env() -> Result<Self> {
        let encoded = std::env::var("LINGUIST_CATALOG_KEY")
            .context("set LINGUIST_CATALOG_KEY to a shared random 32-byte hex key")?;
        Self::from_hex(&encoded)
    }

    /// Constructs catalog keys from 64 hexadecimal characters.
    ///
    /// # Errors
    /// Returns an error if the encoding is malformed.
    pub fn from_hex(encoded: &str) -> Result<Self> {
        let bytes = encoded.as_bytes();
        ensure!(
            bytes.len() == 64,
            "LINGUIST_CATALOG_KEY must be 64 hex characters"
        );
        let mut master = [0; 32];
        for (dest, [high, low]) in master.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *dest = hex_digit(*high)? * 16 + hex_digit(*low)?;
        }
        let key = hmac::Key::new(hmac::HMAC_SHA256, &master);
        let derive = |label| tag_bytes(hmac::sign(&key, label));
        Ok(Self {
            fingerprints: hmac::Key::new(hmac::HMAC_SHA256, &derive(b"linguist catalog v1")),
            upstream: derive(b"linguist upstream keys v1"),
            mcp_token: derive(b"linguist mcp token v1"),
            script_secrets: derive(b"linguist script secrets v1"),
        })
    }

    /// Authenticates canonical catalog contents without storing plaintext fingerprints.
    pub(super) fn fingerprint(&self, bytes: &[u8]) -> [u8; 32] {
        tag_bytes(hmac::sign(&self.fingerprints, bytes))
    }

    /// Identifies the shared master key without revealing it.
    pub(crate) fn key_tag(&self) -> [u8; 32] {
        self.fingerprint(b"linguist catalog key check")
    }

    /// Encrypts one provider key with a random nonce bound to the provider ID.
    pub(crate) fn seal_provider(&self, provider_id: &str, key: &str) -> Result<Option<Vec<u8>>> {
        if key.is_empty() {
            return Ok(None);
        }
        seal_with_key(&self.upstream, provider_id.as_bytes(), key).map(Some)
    }

    /// Authenticates and decrypts a stored provider key.
    pub(crate) fn open_provider(
        &self,
        provider_id: &str,
        stored: Option<Vec<u8>>,
    ) -> Result<String> {
        let Some(data) = stored else {
            return Ok(String::new());
        };
        open_with_key(&self.upstream, provider_id.as_bytes(), &data)
    }

    /// Encrypts the temporary MCP access token with a random nonce.
    ///
    /// # Errors
    /// Returns an error if nonce generation or AEAD sealing fails.
    pub(crate) fn seal_mcp_token(&self, token: &str) -> Result<Vec<u8>> {
        seal_with_key(&self.mcp_token, b"mcp_temp_token_v1", token)
    }

    /// Authenticates and decrypts the stored temporary MCP access token.
    ///
    /// # Errors
    /// Returns an error if the ciphertext is malformed or fails authentication.
    pub(crate) fn open_mcp_token(&self, stored: &[u8]) -> Result<String> {
        open_with_key(&self.mcp_token, b"mcp_temp_token_v1", stored)
    }

    /// Encrypts script-scoped Inspector secret values with a random nonce bound to `script_id`.
    ///
    /// # Errors
    /// Returns an error if serialization, nonce generation, or AEAD sealing fails.
    pub(crate) fn seal_script_secrets(
        &self,
        script_id: &str,
        secrets: &BTreeMap<String, String>,
    ) -> Result<Option<Vec<u8>>> {
        if secrets.is_empty() {
            return Ok(None);
        }
        let encoded = serde_json::to_string(secrets)
            .context("failed to serialize script secret config")?;
        seal_with_key(&self.script_secrets, script_id.as_bytes(), &encoded).map(Some)
    }

    /// Authenticates and decrypts script-scoped Inspector secret values.
    ///
    /// # Errors
    /// Returns an error if ciphertext decryption or JSON decoding fails.
    pub(crate) fn open_script_secrets(
        &self,
        script_id: &str,
        stored: Option<Vec<u8>>,
    ) -> Result<BTreeMap<String, String>> {
        let Some(data) = stored else {
            return Ok(BTreeMap::new());
        };
        let decoded = open_with_key(&self.script_secrets, script_id.as_bytes(), &data)?;
        if decoded.trim().is_empty() {
            return Ok(BTreeMap::new());
        }
        serde_json::from_str(&decoded).context("invalid encrypted script secret payload")
    }
}

/// Seals `plaintext` using ChaCha20-Poly1305 with a random nonce and domain-separated `aad`.
fn seal_with_key(raw_key: &[u8; 32], aad: &[u8], plaintext: &str) -> Result<Vec<u8>> {
    let mut nonce = [0; aead::NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow!("catalog nonce generation failed"))?;
    let mut data = plaintext.as_bytes().to_vec();
    build_aead_key(raw_key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(aad),
            &mut data,
        )
        .map_err(|_| anyhow!("catalog credential encryption failed"))?;
    Ok([nonce.as_slice(), &data].concat())
}

/// Opens and authenticates `stored` ciphertext sealed by [`seal_with_key`].
fn open_with_key(raw_key: &[u8; 32], aad: &[u8], stored: &[u8]) -> Result<String> {
    let mut data = stored.to_vec();
    let (nonce, ciphertext) = data
        .split_at_mut_checked(aead::NONCE_LEN)
        .context("invalid encrypted catalog credential")?;
    let nonce = Nonce::try_assume_unique_for_key(nonce)
        .map_err(|_| anyhow!("invalid catalog credential nonce"))?;
    let bytes = build_aead_key(raw_key)?
        .open_in_place(nonce, Aad::from(aad), ciphertext)
        .map_err(|_| anyhow!("cannot unlock catalog credential"))?;
    String::from_utf8(bytes.to_vec()).context("invalid catalog credential encoding")
}

/// Builds a `ring` ChaCha20-Poly1305 key from raw 32-byte key material.
fn build_aead_key(raw_key: &[u8; 32]) -> Result<LessSafeKey> {
    UnboundKey::new(&aead::CHACHA20_POLY1305, raw_key)
        .map(LessSafeKey::new)
        .map_err(|_| anyhow!("invalid catalog encryption key"))
}

/// Compares incoming and console tokens without short-circuiting on a differing byte.
pub(crate) fn tokens_equal(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// Copies a SHA-256 HMAC tag to a fixed buffer.
fn tag_bytes(tag: hmac::Tag) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes.copy_from_slice(tag.as_ref());
    bytes
}

/// Decodes one ASCII hexadecimal digit without including key material in errors.
fn hex_digit(byte: u8) -> Result<u8> {
    (char::from(byte))
        .to_digit(16)
        .and_then(|n| u8::try_from(n).ok())
        .context("LINGUIST_CATALOG_KEY must be 64 hex characters")
}
