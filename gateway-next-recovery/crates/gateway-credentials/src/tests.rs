use super::*;
use std::fs;
use tempfile::tempdir;

#[cfg(windows)]
use super::aes_test::PlatformVault as FileVault;
#[cfg(not(windows))]
use super::platform::PlatformVault as FileVault;

#[test]
fn round_trip_survives_reopen_and_is_randomized() -> Result<()> {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Vault>();
    let dir = tempdir()?;
    let key_path = dir.path().join("vault.key");
    let secret = "fake-upstream-credential-仅用于测试";
    let first = {
        let vault = Vault::open(&key_path)?;
        let first = vault.encrypt(secret, "source-a")?;
        let second = vault.encrypt(secret, "source-a")?;
        assert_ne!(first, second);
        assert!(!first.contains(secret));
        assert_eq!(vault.decrypt(&first, "source-a")?, secret);
        let empty = vault.encrypt("", "source-a")?;
        assert_eq!(vault.decrypt(&empty, "source-a")?, "");
        first
    };
    assert_eq!(Vault::open(&key_path)?.decrypt(&first, "source-a")?, secret);
    #[cfg(windows)]
    assert!(!key_path.exists());
    #[cfg(not(windows))]
    assert_eq!(fs::metadata(&key_path)?.len(), 32);
    Ok(())
}

#[test]
fn wrong_purpose_tampering_plaintext_and_unknown_versions_fail_closed() -> Result<()> {
    let dir = tempdir()?;
    let vault = Vault::open(&dir.path().join("vault.key"))?;
    let secret = "fake-sensitive-sentinel";
    let ciphertext = vault.encrypt(secret, "source-sensitive-id")?;
    let mut damaged = STANDARD.decode(ciphertext.strip_prefix(platform::ENVELOPE).unwrap())?;
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    let altered = format!("{}{}", platform::ENVELOPE, STANDARD.encode(damaged));
    for (input, purpose) in [
        (ciphertext.as_str(), "source-other"),
        (altered.as_str(), "source-sensitive-id"),
        (secret, "source-sensitive-id"),
        (
            "plaintext:v1:fake-sensitive-sentinel",
            "source-sensitive-id",
        ),
        ("dpapi:v999:AAAA", "source-sensitive-id"),
        ("aes256gcm:v999:AAAA", "source-sensitive-id"),
        (platform::ENVELOPE, "source-sensitive-id"),
        (ciphertext.as_str(), ""),
    ] {
        let error = vault
            .decrypt(input, purpose)
            .expect_err("must reject invalid input");
        let message = format!("{error:#}");
        assert!(!message.contains(secret));
        assert!(!message.contains("source-sensitive-id"));
        assert!(!message.contains(&ciphertext));
    }
    for payload in ["!not-base64!", "AA==", "AAAA"] {
        assert!(vault
            .decrypt(&format!("{}{payload}", platform::ENVELOPE), "source-a")
            .is_err());
    }
    assert!(vault.encrypt(secret, "").is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
fn dpapi_never_reads_or_creates_a_key_file() -> Result<()> {
    let dir = tempdir()?;
    let key_path = dir.path().join("unused.key");
    fs::write(&key_path, "not a key")?;
    let vault = Vault::open(&key_path)?;
    assert_eq!(vault.backend(), "windows_dpapi");
    let ciphertext = vault.encrypt("fake-secret", "source-a")?;
    let ignored_path = dir.path().join("missing-parent").join("unused.key");
    assert_eq!(
        Vault::open(&ignored_path)?.decrypt(&ciphertext, "source-a")?,
        "fake-secret"
    );
    assert_eq!(fs::read(&key_path)?, b"not a key");
    assert!(!ignored_path.parent().unwrap().exists());
    assert!(vault.decrypt("aes256gcm:v1:AAAA", "source-a").is_err());
    Ok(())
}

#[test]
fn aes_key_file_round_trip_wrong_key_purpose_and_tamper_rejection() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("separate").join("vault.key");
    let vault = FileVault::open(&path)?;
    let original_key = fs::read(&path)?;
    assert_eq!(original_key.len(), 32);
    let context = purpose_context("source-a")?;
    let secret = b"fake-aes-upstream-secret";
    let encrypted = vault.encrypt(secret, &context)?;
    assert_ne!(encrypted, vault.encrypt(secret, &context)?);
    assert!(!encrypted.windows(secret.len()).any(|part| part == secret));
    assert_eq!(vault.decrypt(&encrypted, &context)?, secret);
    drop(vault);
    let reopened = FileVault::open(&path)?;
    assert_eq!(fs::read(&path)?, original_key);
    assert_eq!(reopened.decrypt(&encrypted, &context)?, secret);
    assert!(reopened
        .decrypt(&encrypted, &purpose_context("source-b")?)
        .is_err());
    let different = FileVault::open(&dir.path().join("different.key"))?;
    assert!(different.decrypt(&encrypted, &context).is_err());
    let mut damaged = encrypted.clone();
    damaged[12] ^= 1;
    assert!(reopened.decrypt(&damaged, &context).is_err());
    for len in [0, 1, 12, 27, encrypted.len() - 1] {
        assert!(reopened.decrypt(&encrypted[..len], &context).is_err());
    }
    // Losing the file may provision a new key, but can never recover old data
    // via a default key or plaintext fallback.
    fs::remove_file(&path)?;
    assert!(FileVault::open(&path)?
        .decrypt(&encrypted, &context)
        .is_err());
    Ok(())
}

#[test]
fn aes_rejects_bad_key_files_without_replacing_them() -> Result<()> {
    let dir = tempdir()?;
    assert!(FileVault::open(Path::new("")).is_err());
    assert!(FileVault::open(dir.path()).is_err());
    for length in [0, 1, 31, 33, 4096] {
        let path = dir.path().join(format!("invalid-{length}.key"));
        let content = vec![42; length];
        fs::write(&path, &content)?;
        assert!(FileVault::open(&path).is_err());
        assert_eq!(fs::read(&path)?, content);
    }
    let parent = dir.path().join("not-a-directory");
    fs::write(&parent, "fake-invalid-key-path")?;
    let error = FileVault::open(&parent.join("vault.key")).err().unwrap();
    assert!(!format!("{error:#}").contains("fake-invalid-key-path"));
    Ok(())
}

#[test]
fn concurrent_aes_initialization_uses_one_complete_key() -> Result<()> {
    use std::sync::{Arc, Barrier};
    let dir = tempdir()?;
    let path = dir.path().join("vault.key");
    let barrier = Arc::new(Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let path = path.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || -> Result<_> {
                barrier.wait();
                FileVault::open(&path)?.encrypt(b"fake-secret", b"source-a")
            })
        })
        .collect();
    let ciphertexts: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().expect("key-file thread panicked"))
        .collect::<Result<_>>()?;
    let vault = FileVault::open(&path)?;
    for ciphertext in ciphertexts {
        assert_eq!(vault.decrypt(&ciphertext, b"source-a")?, b"fake-secret");
    }
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn aes_enforces_private_key_permissions_and_rejects_symlinks() -> Result<()> {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempdir()?;
    let path = dir.path().join("vault.key");
    FileVault::open(&path)?;
    assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    assert!(FileVault::open(&path).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let link = dir.path().join("link.key");
    symlink(&path, &link)?;
    assert!(FileVault::open(&link).is_err());
    Ok(())
}
