use anyhow::{anyhow, ensure, Result};
use std::{path::Path, ptr};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};
use zeroize::Zeroize;

pub const BACKEND: &str = "windows_dpapi";
pub const ENVELOPE: &str = "dpapi:v1:";

pub struct PlatformVault;

impl PlatformVault {
    pub fn open(_key_path: &Path) -> Result<Self> {
        Ok(Self)
    }

    pub fn encrypt(&self, plaintext: &[u8], context: &[u8]) -> Result<Vec<u8>> {
        let input = input_blob(plaintext)?;
        let entropy = input_blob(context)?;
        let mut output = OwnedBlob::new();
        // SAFETY: Input/entropy point to live buffers for this synchronous call.
        // DPAPI treats them as read-only and allocates output with LocalAlloc.
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        };
        ensure!(ok != 0, "credential encryption failed");
        output.copy_bytes()
    }

    pub fn decrypt(&self, ciphertext: &[u8], context: &[u8]) -> Result<Vec<u8>> {
        let input = input_blob(ciphertext)?;
        let entropy = input_blob(context)?;
        let mut output = OwnedBlob::new();
        // SAFETY: As above. No UI or machine-scope fallback is permitted; the
        // authenticated entropy binds this credential to its owning source.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        };
        ensure!(ok != 0, "credential decryption failed");
        output.copy_bytes()
    }
}

fn input_blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| anyhow!("credential input too large"))?,
        pbData: bytes.as_ptr().cast_mut(),
    })
}

struct OwnedBlob(CRYPT_INTEGER_BLOB);

impl OwnedBlob {
    fn new() -> Self {
        Self(CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        })
    }

    fn copy_bytes(&self) -> Result<Vec<u8>> {
        if self.0.cbData == 0 {
            return Ok(Vec::new());
        }
        ensure!(!self.0.pbData.is_null(), "credential operation failed");
        // SAFETY: Successful DPAPI calls return cbData readable bytes, owned
        // by this guard until Drop. Never expose the allocation itself.
        Ok(unsafe { std::slice::from_raw_parts(self.0.pbData, self.0.cbData as usize).to_vec() })
    }
}

impl Drop for OwnedBlob {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // SAFETY: This buffer was allocated by DPAPI, is uniquely owned,
            // and must be released by LocalFree. Wipe plaintext before release.
            unsafe {
                std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}
