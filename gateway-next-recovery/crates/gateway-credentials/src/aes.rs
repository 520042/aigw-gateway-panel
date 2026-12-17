use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, ensure, Result};
use rand::{rngs::OsRng, RngCore};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

#[cfg(not(windows))]
pub const BACKEND: &str = "aes256gcm_key_file";
#[cfg(not(windows))]
pub const ENVELOPE: &str = "aes256gcm:v1:";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

pub struct PlatformVault {
    key: Zeroizing<[u8; KEY_LEN]>,
}

impl PlatformVault {
    pub fn open(key_path: &Path) -> Result<Self> {
        ensure!(
            !key_path.as_os_str().is_empty() && key_path.file_name().is_some(),
            "a separate credential key file is required"
        );
        match fs::symlink_metadata(key_path) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => create_key(key_path)?,
            Err(_) => return Err(anyhow!("credential key file unavailable")),
        }
        Ok(Self {
            key: read_key(key_path)?,
        })
    }

    pub fn encrypt(&self, plaintext: &[u8], context: &[u8]) -> Result<Vec<u8>> {
        let cipher = Aes256Gcm::new_from_slice(self.key.as_ref())
            .map_err(|_| anyhow!("credential key invalid"))?;
        let mut nonce = [0u8; NONCE_LEN];
        OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| anyhow!("credential randomness unavailable"))?;
        let encrypted = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: context,
                },
            )
            .map_err(|_| anyhow!("credential encryption failed"))?;
        let mut envelope = nonce.to_vec();
        envelope.extend_from_slice(&encrypted);
        Ok(envelope)
    }

    pub fn decrypt(&self, ciphertext: &[u8], context: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            ciphertext.len() >= NONCE_LEN + TAG_LEN,
            "invalid credential envelope"
        );
        let cipher = Aes256Gcm::new_from_slice(self.key.as_ref())
            .map_err(|_| anyhow!("credential key invalid"))?;
        cipher
            .decrypt(
                Nonce::from_slice(&ciphertext[..NONCE_LEN]),
                Payload {
                    msg: &ciphertext[NONCE_LEN..],
                    aad: context,
                },
            )
            .map_err(|_| anyhow!("credential decryption failed"))
    }
}

fn read_key(path: &Path) -> Result<Zeroizing<[u8; KEY_LEN]>> {
    let before =
        fs::symlink_metadata(path).map_err(|_| anyhow!("credential key file unavailable"))?;
    ensure!(before.is_file(), "credential key must be a regular file");
    let mut file = File::open(path).map_err(|_| anyhow!("credential key file unavailable"))?;
    let metadata = file
        .metadata()
        .map_err(|_| anyhow!("credential key file unavailable"))?;
    ensure!(
        metadata.is_file() && metadata.len() == KEY_LEN as u64,
        "credential key file invalid"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        ensure!(
            before.dev() == metadata.dev() && before.ino() == metadata.ino(),
            "credential key file changed during open"
        );
        ensure!(
            metadata.permissions().mode() & 0o077 == 0,
            "credential key file must be owner-only"
        );
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    file.read_exact(key.as_mut())
        .map_err(|_| anyhow!("credential key file invalid"))?;
    let mut extra = [0u8; 1];
    ensure!(
        file.read(&mut extra)
            .map_err(|_| anyhow!("credential key file invalid"))?
            == 0,
        "credential key file invalid"
    );
    Ok(key)
}

fn create_key(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|_| anyhow!("credential key directory unavailable"))?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    OsRng
        .try_fill_bytes(key.as_mut())
        .map_err(|_| anyhow!("credential randomness unavailable"))?;
    // Publish only a complete, synced key. Concurrent startup must never
    // overwrite an existing key or observe a partially written key file.
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| anyhow!("credential key file creation failed"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| anyhow!("credential key permissions unavailable"))?;
    }
    temporary
        .write_all(key.as_ref())
        .map_err(|_| anyhow!("credential key file write failed"))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|_| anyhow!("credential key file sync failed"))?;
    match temporary.persist_noclobber(path) {
        Ok(_) => {
            #[cfg(unix)]
            File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(|_| anyhow!("credential key directory sync failed"))?;
            Ok(())
        }
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(_) => Err(anyhow!("credential key file creation failed")),
    }
}
