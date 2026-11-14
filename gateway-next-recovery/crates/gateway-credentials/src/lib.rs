use anyhow::{anyhow, ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::path::Path;
use zeroize::Zeroizing;

#[cfg(not(windows))]
#[path = "aes.rs"]
mod platform;
#[cfg(windows)]
#[path = "dpapi.rs"]
mod platform;

/// Encrypts upstream credentials; the purpose must be the owning source's ID.
///
/// Ciphertexts are versioned and authenticated. A different purpose, key, user
/// (on Windows), or unsupported envelope fails closed; plaintext is never accepted.
pub struct Vault {
    inner: platform::PlatformVault,
}

impl Vault {
    /// Windows uses current-user DPAPI and ignores `key_path`. Elsewhere this
    /// explicitly selected, separate key file is created once, never replaced.
    pub fn open(key_path: &Path) -> Result<Self> {
        Ok(Self {
            inner: platform::PlatformVault::open(key_path)?,
        })
    }

    pub fn backend(&self) -> &'static str {
        platform::BACKEND
    }

    pub fn encrypt(&self, plaintext: &str, purpose: &str) -> Result<String> {
        let context = purpose_context(purpose)?;
        let ciphertext = self.inner.encrypt(plaintext.as_bytes(), &context)?;
        Ok(format!(
            "{}{}",
            platform::ENVELOPE,
            STANDARD.encode(ciphertext)
        ))
    }

    pub fn decrypt(&self, ciphertext: &str, purpose: &str) -> Result<String> {
        let context = purpose_context(purpose)?;
        let payload = ciphertext
            .strip_prefix(platform::ENVELOPE)
            .ok_or_else(|| anyhow!("unsupported credential envelope"))?;
        let ciphertext = STANDARD
            .decode(payload)
            .map_err(|_| anyhow!("invalid credential envelope"))?;
        ensure!(!ciphertext.is_empty(), "invalid credential envelope");
        let plaintext = Zeroizing::new(self.inner.decrypt(&ciphertext, &context)?);
        std::str::from_utf8(&plaintext)
            .map(str::to_owned)
            .map_err(|_| anyhow!("invalid decrypted credential"))
    }
}

fn purpose_context(purpose: &str) -> Result<Vec<u8>> {
    ensure!(!purpose.is_empty(), "credential purpose is required");
    let mut context = b"gateway/upstream-credential/v1\0".to_vec();
    context.extend_from_slice(purpose.as_bytes());
    Ok(context)
}

// Exercise the portable implementation on Windows too, without enabling it as
// a runtime fallback. Unix-specific file permission checks still need Unix CI.
#[cfg(all(test, windows))]
#[path = "aes.rs"]
mod aes_test;

#[cfg(test)]
mod tests;
